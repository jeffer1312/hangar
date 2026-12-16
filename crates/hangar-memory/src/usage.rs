//! Uso da memória pelos agentes: contagem por dia, por nota e as últimas ações, para a página da
//! Memória e a telemetria. Mora em `memory/usage/`, fora da pasta privada: nunca replica, não entra
//! no Sonho nem no export. Ações do dono entram só nas últimas ações, sem somar no uso.
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate, TimeZone};
use hangar_core::fs::{atomic_write, lock_file, read_replaced};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::layer::{self, Layer};
use crate::{Error, fingerprint};

/// Provedor das ações do dono pela página.
pub const OWNER: &str = "owner";
pub const KEPT_DAYS: u64 = 90;
pub const RECENT_MAX: usize = 200;
pub const LABEL_CHARS: usize = 80;
pub const WEEK: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Search,
    Read,
    Save,
    Forget,
    /// Consulta automática pelo pedido da conversa.
    Recall,
    /// Notas postas no início da conversa.
    Brief,
    Import,
}

impl Action {
    const ALL: [Action; 7] = [
        Action::Search,
        Action::Read,
        Action::Save,
        Action::Forget,
        Action::Recall,
        Action::Brief,
        Action::Import,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Action::Search => "search",
            Action::Read => "read",
            Action::Save => "save",
            Action::Forget => "forget",
            Action::Recall => "recall",
            Action::Brief => "brief",
            Action::Import => "import",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Hit,
    /// Busca real sem nenhum resultado.
    Empty,
}

/// Uma ação. `note_ids` vêm qualificados como nas ferramentas (`pessoal:x`); sem prefixo é do
/// `project`. `label` (texto buscado ou título) só vai às últimas ações.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Segundos Unix.
    pub at: i64,
    pub project: String,
    pub provider: String,
    pub action: Action,
    pub result: Outcome,
    pub layer: Layer,
    pub note_ids: Vec<String>,
    pub hits: u32,
    pub label: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    #[serde(default)]
    pub hit: u32,
    #[serde(default)]
    pub empty: u32,
}

/// Uma linha do dia: projeto × provedor × ação × camada.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Count {
    pub project: String,
    pub provider: String,
    pub action: Action,
    #[serde(serialize_with = "layer_name")]
    pub layer: Layer,
    pub hit: u32,
    pub empty: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Day {
    /// `AAAA-MM-DD` no fuso da máquina.
    pub date: String,
    pub counts: Vec<Count>,
}

/// Uso de uma nota. `reads` soma leitura explícita e acerto da consulta automática; `shown`, a
/// nota posta no início da conversa. `days` são as leituras dos últimos 7 dias, o último é hoje.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NoteUses {
    pub reads: u64,
    pub shown: u64,
    pub last_at: Option<i64>,
    pub last_provider: Option<String>,
    pub days: [u32; WEEK],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub at: i64,
    pub project: String,
    pub provider: String,
    pub action: Action,
    pub result: Outcome,
    #[serde(serialize_with = "layer_name", deserialize_with = "layer_parse")]
    pub layer: Layer,
    pub hits: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_ids: Vec<String>,
}

fn layer_name<S: serde::Serializer>(layer: &Layer, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(layer.name())
}

fn layer_parse<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Layer, D::Error> {
    let name = String::deserialize(d)?;
    Layer::parse(&name).ok_or_else(|| serde::de::Error::custom("camada desconhecida"))
}

/// projeto → provedor → ação → camada → contagem.
type DayFile = BTreeMap<String, BTreeMap<String, BTreeMap<String, BTreeMap<String, Counts>>>>;

#[derive(Default, Serialize, Deserialize)]
struct NoteEntry {
    #[serde(default)]
    reads: u64,
    #[serde(default)]
    shown: u64,
    #[serde(default)]
    last_at: i64,
    #[serde(default)]
    last_provider: String,
    /// Último uso de qualquer tipo, só para o corte de 90 dias.
    #[serde(default)]
    used_at: i64,
    #[serde(default)]
    days: BTreeMap<String, u32>,
}

/// Registra a ação. Só a ação do dono deixa de somar no uso.
///
/// # Errors
/// Pasta inválida ou falha de leitura e gravação; arquivo corrompido vira zero e é regravado.
pub fn record(root: &Path, event: &Event) -> Result<(), Error> {
    // Busca sem texto só lista as notas.
    if event.action == Action::Search && event.label.as_deref().is_none_or(|l| l.trim().is_empty()) {
        return Ok(());
    }
    let dir = prepare(root)?;
    let today = day_key(event.at)?;
    let _lock = lock_file(&dir.join("usage.lock"))?;
    // Um ID reaproveitado depois não herda a contagem da nota esquecida.
    if event.action == Action::Forget {
        remove_notes(&dir, &event.project, &event.note_ids)?;
    }
    let mut new_day = false;
    if event.provider != OWNER {
        new_day = bump_day(&dir, &today, event)?;
        bump_notes(&dir, &today, event)?;
        bump_last(&dir, event)?;
    }
    if listed(event) {
        append_recent(&dir, event)?;
    }
    // Um dia só envelhece quando outro começa: varrer a pasta a cada ação seria à toa.
    if new_day {
        prune_days(&dir, &today)?;
    }
    Ok(())
}

/// Uso das notas pedidas, com zero para as que nunca foram usadas. IDs como em [Event::note_ids].
///
/// # Errors
/// Pasta inválida ou falha de leitura.
pub fn note_uses(root: &Path, project: &str, ids: &[String], now: i64) -> Result<BTreeMap<String, NoteUses>, Error> {
    let dir = root.join("usage");
    let week = window(now, WEEK)?;
    let mut out = BTreeMap::new();
    let mut files: BTreeMap<PathBuf, BTreeMap<String, NoteEntry>> = BTreeMap::new();
    for id in ids {
        let (path, local) = note_file(&dir, project, id);
        if !files.contains_key(&path) {
            let loaded = read_json(&path)?;
            files.insert(path.clone(), loaded);
        }
        let uses = files[&path].get(local).map_or_else(NoteUses::default, |entry| NoteUses {
            reads: entry.reads,
            shown: entry.shown,
            last_at: Some(entry.last_at).filter(|_| entry.reads > 0),
            last_provider: Some(entry.last_provider.clone()).filter(|p| !p.is_empty()),
            days: std::array::from_fn(|i| entry.days.get(&week[i]).copied().unwrap_or(0)),
        });
        out.insert(id.clone(), uses);
    }
    Ok(out)
}

/// Os últimos `days` dias até hoje, o mais antigo primeiro; dia sem uso vem vazio.
///
/// # Errors
/// Pasta inválida ou falha de leitura.
pub fn daily(root: &Path, days: usize, now: i64) -> Result<Vec<Day>, Error> {
    let dir = root.join("usage").join("days");
    window(now, days)?
        .into_iter()
        .map(|date| {
            let file: DayFile = read_json(&dir.join(format!("{date}.json")))?;
            Ok(Day { counts: flatten(file), date })
        })
        .collect()
}

/// As últimas ações, a mais nova primeiro.
///
/// # Errors
/// Pasta inválida ou falha de leitura; linha ilegível é pulada.
pub fn recent(root: &Path, limit: usize) -> Result<Vec<Recent>, Error> {
    let mut items = parse_recent(&read_recent(&root.join("usage").join("recent.jsonl"))?);
    items.reverse();
    // O arquivo guarda até o dobro antes de compactar; quem lê vê só as mais novas.
    items.truncate(limit.min(RECENT_MAX));
    Ok(items)
}

/// Apaga o uso das notas que saíram de `place` (projeto ou camada) sem passar por [record]: um ID
/// reaproveitado depois não herda a contagem. IDs como em [Event::note_ids]; numa camada, o ID
/// local ganha o prefixo dela, porque o Desfazer e a sincronização só conhecem o ID do store.
///
/// # Errors
/// Pasta inválida ou falha de leitura e gravação.
pub fn forget_notes(root: &Path, place: &str, ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = match Layer::from_id(place) {
        Some(which) => ids
            .iter()
            .map(|id| match layer::split(id) {
                (Layer::Project, local) => layer::qualify(which, local),
                _ => id.clone(),
            })
            .collect(),
        None => ids.to_vec(),
    };
    let dir = prepare(root)?;
    let _lock = lock_file(&dir.join("usage.lock"))?;
    remove_notes(&dir, place, &ids)
}

/// Última ação de agente no projeto, em segundos Unix.
pub fn last_used(root: &Path, project: &str) -> Option<i64> {
    last_used_all(root).ok()?.get(project).copied()
}

/// Última ação de agente de cada projeto, em segundos Unix.
///
/// # Errors
/// Falha de leitura; arquivo corrompido vira vazio.
pub fn last_used_all(root: &Path) -> Result<BTreeMap<String, i64>, Error> {
    read_json(&root.join("usage").join("last.json"))
}

fn prepare(root: &Path) -> Result<PathBuf, Error> {
    let dir = root.join("usage");
    for path in [&dir, &dir.join("days"), &dir.join("notes")] {
        if path.is_symlink() {
            return Err(Error::Unavailable);
        }
        std::fs::create_dir_all(path)?;
    }
    Ok(dir)
}

fn day_key(at: i64) -> Result<String, Error> {
    Ok(date_of(at)?.format("%Y-%m-%d").to_string())
}

fn date_of(at: i64) -> Result<NaiveDate, Error> {
    Local
        .timestamp_opt(at, 0)
        .earliest()
        .map(|t| t.date_naive())
        .ok_or(Error::Invalid)
}

/// Datas dos últimos `days` dias até a de `now`, a mais antiga primeiro.
fn window(now: i64, days: usize) -> Result<Vec<String>, Error> {
    let today = date_of(now)?;
    (0..days)
        .rev()
        .map(|back| {
            today
                .checked_sub_days(chrono::Days::new(back as u64))
                .map(|d| d.format("%Y-%m-%d").to_string())
                .ok_or(Error::Invalid)
        })
        .collect()
}

/// Ausente ou corrompido vira o padrão; o próximo registro regrava inteiro.
fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T, Error> {
    match read_replaced(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), Error> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    atomic_write(path, &bytes)?;
    Ok(())
}

/// Soma a ação no dia; `true` quando o arquivo do dia nasceu agora.
fn bump_day(dir: &Path, today: &str, event: &Event) -> Result<bool, Error> {
    let path = dir.join("days").join(format!("{today}.json"));
    let created = !path.exists();
    let mut file: DayFile = read_json(&path)?;
    let counts = file
        .entry(event.project.clone())
        .or_default()
        .entry(event.provider.clone())
        .or_default()
        .entry(event.action.name().to_owned())
        .or_default()
        .entry(event.layer.name().to_owned())
        .or_default();
    match event.result {
        Outcome::Hit => counts.hit += 1,
        Outcome::Empty => counts.empty += 1,
    }
    write_json(&path, &file)?;
    Ok(created)
}

/// Arquivo de uso das notas do lugar do ID e o ID local dentro dele.
fn note_file<'a>(dir: &Path, project: &str, id: &'a str) -> (PathBuf, &'a str) {
    let (which, local) = layer::split(id);
    let place = which.dir().unwrap_or(project);
    let safe = !place.is_empty()
        && place.len() <= 128
        && place.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    let name = if safe { place.to_owned() } else { fingerprint(place.as_bytes()) };
    (dir.join("notes").join(format!("{name}.json")), local)
}

fn bump_notes(dir: &Path, today: &str, event: &Event) -> Result<(), Error> {
    let reading = match (event.action, event.result) {
        (Action::Read | Action::Recall, Outcome::Hit) => true,
        (Action::Brief, Outcome::Hit) => false,
        _ => return Ok(()),
    };
    let mut grouped: BTreeMap<PathBuf, Vec<&str>> = BTreeMap::new();
    for id in &event.note_ids {
        let (path, local) = note_file(dir, &event.project, id);
        grouped.entry(path).or_default().push(local);
    }
    let week = window(event.at, WEEK)?;
    let horizon = event.at - (KEPT_DAYS * 86_400) as i64;
    for (path, ids) in grouped {
        let mut file: BTreeMap<String, NoteEntry> = read_json(&path)?;
        for id in ids {
            let entry = file.entry(id.to_owned()).or_default();
            // A última leitura descreve leitura, nunca a abertura de uma conversa.
            if reading {
                entry.reads += 1;
                *entry.days.entry(today.to_owned()).or_default() += 1;
                entry.last_at = entry.last_at.max(event.at);
                entry.last_provider.clone_from(&event.provider);
            } else {
                entry.shown += 1;
            }
            entry.used_at = entry.used_at.max(event.at);
        }
        for entry in file.values_mut() {
            entry.days.retain(|day, _| week.contains(day));
        }
        file.retain(|_, entry| entry.used_at.max(entry.last_at) >= horizon);
        write_json(&path, &file)?;
    }
    Ok(())
}

fn remove_notes(dir: &Path, project: &str, ids: &[String]) -> Result<(), Error> {
    let mut grouped: BTreeMap<PathBuf, Vec<&str>> = BTreeMap::new();
    for id in ids {
        let (path, local) = note_file(dir, project, id);
        grouped.entry(path).or_default().push(local);
    }
    for (path, ids) in grouped {
        let mut file: BTreeMap<String, NoteEntry> = read_json(&path)?;
        let before = file.len();
        file.retain(|id, _| !ids.contains(&id.as_str()));
        if file.len() != before {
            write_json(&path, &file)?;
        }
    }
    Ok(())
}

fn bump_last(dir: &Path, event: &Event) -> Result<(), Error> {
    let path = dir.join("last.json");
    let mut file: BTreeMap<String, i64> = read_json(&path)?;
    let at = file.entry(event.project.clone()).or_default();
    *at = (*at).max(event.at);
    write_json(&path, &file)
}

/// A abertura e a consulta automática vazia acontecem em toda conversa e esconderiam o resto.
fn listed(event: &Event) -> bool {
    !matches!(
        (event.action, event.result),
        (Action::Brief, _) | (Action::Recall, Outcome::Empty)
    )
}

fn read_recent(path: &Path) -> Result<Vec<u8>, Error> {
    match read_replaced(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn parse_recent(bytes: &[u8]) -> Vec<Recent> {
    bytes
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect()
}

fn append_recent(dir: &Path, event: &Event) -> Result<(), Error> {
    let path = dir.join("recent.jsonl");
    let item = Recent {
        at: event.at,
        project: event.project.clone(),
        provider: event.provider.clone(),
        action: event.action,
        result: event.result,
        layer: event.layer,
        hits: event.hits,
        label: event
            .label
            .as_deref()
            .map(|l| l.trim().chars().take(LABEL_CHARS).collect::<String>())
            .filter(|l| !l.is_empty()),
        note_ids: event.note_ids.clone(),
    };
    let current = read_recent(&path)?;
    // Acrescentar uma linha evita regravar o arquivo a cada ação; ele só é reescrito no dobro.
    // Atalho no lugar do arquivo é substituído pela regravação, como antes, e nunca seguido.
    if !path.is_symlink() && current.iter().filter(|b| **b == b'\n').count() < 2 * RECENT_MAX {
        let mut out = Vec::new();
        // Linha cortada por uma queda não pode engolir a próxima.
        if current.last().is_some_and(|b| *b != b'\n') {
            out.push(b'\n');
        }
        serde_json::to_writer(&mut out, &item).map_err(|_| Error::Invalid)?;
        out.push(b'\n');
        let mut options = std::fs::OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?.write_all(&out)?;
        return Ok(());
    }
    let mut items = parse_recent(&current);
    items.push(item);
    let skip = items.len().saturating_sub(RECENT_MAX);
    let mut out = Vec::new();
    for item in &items[skip..] {
        serde_json::to_writer(&mut out, item).map_err(|_| Error::Invalid)?;
        out.push(b'\n');
    }
    atomic_write(&path, &out)?;
    Ok(())
}

/// Apaga os dias além de [KEPT_DAYS]; o nome do arquivo é a data.
fn prune_days(dir: &Path, today: &str) -> Result<(), Error> {
    let today = NaiveDate::parse_from_str(today, "%Y-%m-%d").map_err(|_| Error::Invalid)?;
    let Some(limit) = today.checked_sub_days(chrono::Days::new(KEPT_DAYS)) else {
        return Ok(());
    };
    for entry in std::fs::read_dir(dir.join("days"))?.flatten() {
        let name = entry.file_name();
        let Some(date) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .and_then(|n| NaiveDate::parse_from_str(n, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if date < limit {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn flatten(file: DayFile) -> Vec<Count> {
    let mut out = Vec::new();
    for (project, providers) in file {
        for (provider, actions) in providers {
            for (action, layers) in actions {
                let Some(action) = Action::parse(&action) else { continue };
                for (layer, counts) in layers {
                    let Some(layer) = Layer::parse(&layer) else { continue };
                    out.push(Count {
                        project: project.clone(),
                        provider: provider.clone(),
                        action,
                        layer,
                        hit: counts.hit,
                        empty: counts.empty,
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
