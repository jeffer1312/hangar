use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use hangar_api::night::NightReport;
use serde::{Deserialize, Serialize};

fn dir(home: &Path) -> PathBuf { home.join(".hangar").join("night") }
fn state_path(home: &Path) -> PathBuf { dir(home).join("state.json") }

/// O id vira nome de arquivo.
pub fn valid_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    #[serde(default)]
    pub excluded: bool,
    #[serde(default)]
    pub can_merge: bool,
}

/// A noite em curso. `sessions` vai pela chave de registro, que não muda no rename.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Night {
    pub id: String,
    pub started_at: f64,
    pub ends_at: f64,
    #[serde(default)]
    pub notify: bool,
    #[serde(default)]
    pub sessions: BTreeMap<String, Member>,
}

impl Night {
    /// Sessão que o arquivo não conhece abriu depois: entra, sem merge liberado.
    pub fn of(&self, key: &str) -> Member { self.sessions.get(key).cloned().unwrap_or_default() }

    pub fn save(&self, home: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir(home))?;
        hangar_core::fs::atomic_write(&state_path(home), &serde_json::to_vec(self)?)
    }

    pub fn clear(home: &Path) -> io::Result<()> {
        match std::fs::remove_file(state_path(home)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reading { Off, On(Night), Unreadable }

pub fn read(home: &Path) -> Reading {
    match hangar_core::fs::read_replaced(&state_path(home)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_or(Reading::Unreadable, Reading::On),
        Err(error) if error.kind() == ErrorKind::NotFound => Reading::Off,
        Err(_) => Reading::Unreadable,
    }
}

/// A sessão de quem pergunta, pela chave ou, sem ela, pelo nome; `None`: fora do modo. Passada a hora, o modo já não
/// vale, mesmo com o servidor fora do ar. Agente aberto fora do Hangar não tem chave nem nome.
pub fn member(night: &Night, key: Option<&str>, name: Option<&str>, now: f64) -> Option<(String, Member)> {
    if now >= night.ends_at { return None; }
    let found = match (key, name) {
        (Some(key), name) => {
            let mut member = night.of(key);
            if member.name.is_empty() { member.name = name.unwrap_or(key).to_owned(); }
            (key.to_owned(), member)
        }
        (None, Some(name)) => night.sessions.iter().find(|(_, m)| m.name == name).map(|(k, m)| (k.clone(), m.clone()))
            .unwrap_or_else(|| (format!("n:{name}"), Member { name: name.to_owned(), ..Member::default() })),
        (None, None) => return None,
    };
    (!found.1.excluded).then_some(found)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    /// Ação barrada: `what` é o `kind` do relatório.
    Blocked { what: String, detail: String },
    Choice { id: String, question: String, answer: Option<String>, #[serde(default)] options: Vec<String> },
    Changed { id: String, answer: String },
    /// Pergunta que só o dono responde; `interaction` diz no fim se ela segue aberta.
    Open { what: String, detail: String, interaction: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: f64,
    pub key: String,
    pub session: String,
    #[serde(flatten)]
    pub kind: Kind,
}

/// Uma linha por acontecimento. Hook e servidor anexam ao mesmo arquivo.
pub struct Journal(PathBuf);

impl Journal {
    pub fn new(home: &Path, id: &str) -> Self { Self(dir(home).join(format!("{id}.jsonl"))) }

    pub fn append(&self, event: &Event) -> io::Result<()> {
        if let Some(parent) = self.0.parent() { std::fs::create_dir_all(parent)?; }
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        std::fs::OpenOptions::new().create(true).append(true).open(&self.0)?.write_all(&line)
    }

    /// Linha cortada por queda no meio da escrita não esconde as outras.
    pub fn events(&self) -> io::Result<Vec<Event>> {
        match std::fs::read(&self.0) {
            Ok(bytes) => Ok(bytes.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    pub fn remove(&self) -> io::Result<()> { std::fs::remove_file(&self.0) }
}

/// Os relatórios guardados; o mais antigo sai quando passa do limite.
pub struct ReportStore(PathBuf);

const KEPT: usize = 30;

impl ReportStore {
    pub fn new(home: &Path) -> Self { Self(dir(home).join("reports")) }

    pub fn save(&self, report: &NightReport) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        hangar_core::fs::atomic_write(&self.0.join(format!("{}.json", report.id)), &serde_json::to_vec(report)?)?;
        for old in self.list()?.into_iter().skip(KEPT) {
            std::fs::remove_file(self.0.join(format!("{}.json", old.id)))?;
        }
        Ok(())
    }

    /// Do mais novo ao mais antigo.
    pub fn list(&self) -> io::Result<Vec<NightReport>> {
        let entries = match std::fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut found: Vec<NightReport> = entries.flatten().map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| serde_json::from_slice(&hangar_core::fs::read_replaced(&path).ok()?).ok())
            .collect();
        found.sort_by(|a, b| b.started_at.total_cmp(&a.started_at));
        Ok(found)
    }

    pub fn get(&self, id: &str) -> io::Result<Option<NightReport>> {
        if !valid_id(id) { return Ok(None); }
        match hangar_core::fs::read_replaced(&self.0.join(format!("{id}.json"))) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn night() -> Night {
        let member = |name: &str, excluded, can_merge| Member { name: name.into(), excluded, can_merge };
        Night { id: "noite-0001".into(), started_at: 100.0, ends_at: 200.0, notify: false, sessions: BTreeMap::from([
            ("k1".to_owned(), member("a", false, true)), ("k2".to_owned(), member("b", true, false))]) }
    }

    #[test]
    fn a_session_opened_later_joins_without_merge_and_an_excluded_one_stays_out() {
        let night = night();
        assert!(member(&night, Some("k1"), None, 150.0).unwrap().1.can_merge);
        assert_eq!(member(&night, Some("k2"), None, 150.0), None);
        let (key, new) = member(&night, Some("k3"), Some("c"), 150.0).unwrap();
        assert_eq!((key.as_str(), new.name.as_str(), new.can_merge), ("k3", "c", false));
        assert_eq!(member(&night, None, Some("b"), 150.0), None);
    }

    #[test]
    fn the_mode_ends_at_its_hour_even_with_the_file_there_and_never_reaches_an_agent_outside_hangar() {
        assert_eq!(member(&night(), Some("k1"), None, 200.0), None);
        assert_eq!(member(&night(), None, None, 150.0), None);
    }

    #[test]
    fn a_broken_state_is_not_read_as_off() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(read(home.path()), Reading::Off);
        night().save(home.path()).unwrap();
        assert_eq!(read(home.path()), Reading::On(night()));
        std::fs::write(state_path(home.path()), "{").unwrap();
        assert_eq!(read(home.path()), Reading::Unreadable);
        Night::clear(home.path()).unwrap();
        Night::clear(home.path()).unwrap();
        assert_eq!(read(home.path()), Reading::Off);
    }

    #[test]
    fn a_torn_journal_line_does_not_hide_the_others() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(home.path(), "noite-0001");
        let event = Event { at: 1.0, key: "k1".into(), session: "a".into(), kind: Kind::Blocked { what: "eas".into(), detail: "eas build".into() } };
        journal.append(&event).unwrap();
        std::fs::OpenOptions::new().append(true).open(&journal.0).unwrap().write_all(b"{\"at\":2\n").unwrap();
        journal.append(&event).unwrap();
        assert_eq!(journal.events().unwrap(), vec![event.clone(), event]);
    }

    #[test]
    fn report_ids_never_leave_the_folder() {
        assert!(valid_id("5f1c2d3e-aaaa"));
        for bad in ["", "curto", "../../segredo", "com espaço aqui"] { assert!(!valid_id(bad), "{bad}"); }
    }
}
