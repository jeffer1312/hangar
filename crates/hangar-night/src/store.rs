use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use hangar_api::night::NightReport;
use serde::{Deserialize, Serialize};

fn dir(home: &Path) -> PathBuf { home.join(".hangar").join("night") }
fn state_path(home: &Path) -> PathBuf { dir(home).join("state.json") }

/// O erro diz em que arquivo foi.
fn located(path: &Path) -> impl Fn(io::Error) -> io::Error {
    move |error| io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| hangar_core::fs::atomic_write(path, bytes)).map_err(located(path))
}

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
    /// A conversa da sessão: depois que ela fecha, o nome pode ser de outra.
    #[serde(default)]
    pub conversation: Option<String>,
}

/// A noite em curso. `sessions` vai pela chave de registro, que não muda no rename.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Night {
    pub id: String,
    pub started_at: f64,
    pub ends_at: f64,
    #[serde(default)]
    pub notify: bool,
    /// Merge liberado para todas, também as que o arquivo ainda não conhece.
    #[serde(default)]
    pub merge_all: bool,
    #[serde(default)]
    pub sessions: BTreeMap<String, Member>,
}

impl Night {
    /// Sessão que o arquivo não conhece abriu depois: entra, sem merge liberado. A que entrou com a chave ilegível está
    /// guardada pelo nome.
    pub fn of(&self, key: &str, name: &str) -> Member { self.released(self.chosen(key, name)) }

    /// A escolha guardada da sessão, sem a chave que libera todas.
    pub fn chosen(&self, key: &str, name: &str) -> Member {
        self.sessions.get(key).or_else(|| self.sessions.get(&format!("n:{name}"))).cloned().unwrap_or_default()
    }

    fn released(&self, member: Member) -> Member { Member { can_merge: !member.excluded && (member.can_merge || self.merge_all), ..member } }

    pub fn save(&self, home: &Path) -> io::Result<()> { write(&state_path(home), &serde_json::to_vec(self)?) }

    /// Grava `null` em vez de apagar: no Windows, arquivo ausente faz cada leitura esperar o prazo da troca.
    pub fn clear(home: &Path) -> io::Result<()> { write(&state_path(home), b"null") }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reading { Off, On(Night), Unreadable }

pub fn read(home: &Path) -> Reading {
    // Máquina que nunca usou o modo não tem a pasta; a que não se deixa consultar segue para a leitura, que a dá por ilegível.
    if matches!(dir(home).try_exists(), Ok(false)) { return Reading::Off; }
    match hangar_core::fs::read_replaced(&state_path(home)) {
        Ok(bytes) => serde_json::from_slice::<Option<Night>>(&bytes).map_or(Reading::Unreadable, |night| night.map_or(Reading::Off, Reading::On)),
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
            let mut member = night.of(key, name.unwrap_or_default());
            if member.name.is_empty() { member.name = name.unwrap_or(key).to_owned(); }
            (key.to_owned(), member)
        }
        (None, Some(name)) => night.sessions.iter().find(|(_, m)| m.name == name).map(|(k, m)| (k.clone(), night.released(m.clone())))
            .unwrap_or_else(|| (format!("n:{name}"), night.released(Member { name: name.to_owned(), ..Member::default() }))),
        (None, None) => return None,
    };
    (!found.1.excluded).then_some(found)
}

fn told_path(home: &Path, key: &str) -> Option<PathBuf> {
    let safe = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    safe.then(|| dir(home).join("told").join(key))
}

/// Marca que a sessão recebeu a regra: quando o modo acabar, ela precisa ouvir isso.
pub fn told(home: &Path, key: &str) {
    if let Some(path) = told_path(home, key).filter(|path| !path.exists()) && let Err(error) = write(&path, b"") {
        tracing::warn!(code = "night_told_failed", %error, "modo noite: a sessão pode não saber quando o modo acabar");
    }
}

/// Verdadeiro uma vez por sessão que recebeu a regra. A marca que não sai repete o aviso, que é melhor que calar o fim.
pub(crate) fn untold(home: &Path, key: &str) -> bool {
    let Some(path) = told_path(home, key) else { return false };
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => { tracing::warn!(code = "night_told_failed", %error, "modo noite: o aviso do fim vai se repetir"); true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    /// Ação barrada: `what` é o `kind` do relatório.
    Blocked { what: String, detail: String, #[serde(default)] target: Option<String> },
    Choice { id: String, question: String, answer: Option<String>, #[serde(default)] options: Vec<String> },
    Changed { id: String, answer: String },
    /// Pergunta que só o dono responde; `interaction` diz no fim se ela segue aberta.
    Open { what: String, detail: String, interaction: String },
    /// O que a sessão não fez porque só o dono libera; `choice` é a pergunta que o modo tinha respondido.
    Left { detail: String, #[serde(default)] choice: Option<String> },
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
        // Começa linha nova: a anterior pode ter ficado cortada no meio.
        let mut line = vec![b'\n'];
        line.extend(serde_json::to_vec(event)?);
        line.push(b'\n');
        self.0.parent().map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&self.0)?.write_all(&line)).map_err(located(&self.0))
    }

    /// Linha cortada por queda no meio da escrita não esconde as outras.
    pub fn events(&self) -> io::Result<Vec<Event>> {
        match std::fs::read(&self.0) {
            Ok(bytes) => Ok(bytes.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(located(&self.0)(error)),
        }
    }

    /// Guarda com outro nome o diário da noite que acabou sem relatório; `None` sem diário.
    pub fn set_aside(&self) -> io::Result<Option<PathBuf>> {
        let kept = self.0.with_extension("unreported.jsonl");
        match std::fs::rename(&self.0, &kept) {
            Ok(()) => Ok(Some(kept)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(located(&self.0)(error)),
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
        write(&self.0.join(format!("{}.json", report.id)), &serde_json::to_vec(report)?)?;
        for old in self.ids()?.into_iter().skip(KEPT) {
            std::fs::remove_file(self.0.join(format!("{old}.json")))?;
        }
        Ok(())
    }

    /// Do mais novo ao mais antigo pelo nome: o id que o app cria começa pela hora, com largura fixa.
    fn ids(&self) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(located(&self.0)(error)),
        };
        let mut ids: Vec<String> = entries.flatten()
            .filter_map(|entry| Some(entry.file_name().to_str()?.strip_suffix(".json")?.to_owned())).collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        Ok(ids)
    }

    /// O que não se lê não esconde os outros.
    fn readable(&self, id: &str) -> Option<NightReport> {
        self.get(id).unwrap_or_else(|error| {
            if hangar_core::warn_limit::allow(Some(id), "night_report_unreadable") {
                tracing::warn!(code = "night_report_unreadable", path = %self.0.join(format!("{id}.json")).display(), %error, "modo noite: relatório pulado");
            }
            None
        })
    }

    /// Do mais novo ao mais antigo.
    pub fn list(&self) -> io::Result<Vec<NightReport>> { Ok(self.ids()?.iter().filter_map(|id| self.readable(id)).collect()) }

    pub fn newest(&self) -> io::Result<Option<NightReport>> {
        Ok(self.ids()?.iter().find_map(|id| self.readable(id)))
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
        let member = |name: &str, excluded, can_merge| Member { name: name.into(), excluded, can_merge, conversation: None };
        Night { id: "noite-0001".into(), started_at: 100.0, ends_at: 200.0, notify: false, merge_all: false, sessions: BTreeMap::from([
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
    fn releasing_everyone_reaches_new_sessions_but_not_the_excluded_and_keeps_each_choice() {
        let night = Night { merge_all: true, ..night() };
        for (key, name) in [(Some("k1"), None), (Some("k3"), Some("c")), (None, Some("a")), (None, Some("nova"))] {
            assert!(member(&night, key, name, 150.0).unwrap().1.can_merge, "{key:?} {name:?}");
        }
        assert_eq!(member(&night, Some("k2"), None, 150.0), None);
        assert!(!night.of("k2", "b").can_merge && !night.chosen("k3", "c").can_merge);
    }

    #[test]
    fn a_session_saved_by_name_is_the_same_when_its_key_shows_up() {
        let mut night = night();
        night.sessions.insert("n:d".into(), Member { name: "d".into(), excluded: true, ..Default::default() });
        assert_eq!(member(&night, Some("k4"), Some("d"), 150.0), None);
    }

    #[test]
    fn who_heard_the_rule_hears_the_end_once_and_who_did_not_hears_nothing() {
        let home = tempfile::tempdir().unwrap();
        night().save(home.path()).unwrap();
        let said = |key, now| crate::notice(home.path(), Some(key), None, now);
        assert_eq!(said("k1", 150.0), Some(crate::rule(true)));
        assert_eq!((said("k1", 200.0).as_deref(), said("k1", 201.0)), (Some(crate::ENDED), None));
        assert_eq!(said("k2", 200.0), None);
    }

    #[test]
    fn a_blocked_command_is_noted_without_its_credential() {
        let home = tempfile::tempdir().unwrap();
        assert!(crate::block(home.path(), &night(), ("k1".into(), Member::default()), "message", "envia password=hunter2 ao grupo", None, 1.0));
        let events = Journal::new(home.path(), "noite-0001").events().unwrap();
        assert!(matches!(&events[0].kind, Kind::Blocked { detail, .. } if detail.starts_with("envia") && !detail.contains("hunter2")));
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
    fn a_folder_without_the_state_or_with_it_cleared_is_off() {
        let home = tempfile::tempdir().unwrap();
        ReportStore::new(home.path()).save(&NightReport { id: "n-00000001".into(), ..Default::default() }).unwrap();
        assert_eq!(read(home.path()), Reading::Off);
        night().save(home.path()).unwrap();
        Night::clear(home.path()).unwrap();
        assert_eq!(std::fs::read(state_path(home.path())).unwrap(), b"null");
        assert_eq!(read(home.path()), Reading::Off);
    }

    #[test]
    fn the_newest_report_comes_by_its_name_and_the_oldest_leaves() {
        let home = tempfile::tempdir().unwrap();
        let store = ReportStore::new(home.path());
        assert_eq!(store.newest().unwrap(), None);
        for n in 0..=KEPT { store.save(&NightReport { id: format!("n-{n:08}"), ..Default::default() }).unwrap(); }
        assert_eq!(store.newest().unwrap().map(|report| report.id), Some(format!("n-{KEPT:08}")));
        assert_eq!((store.list().unwrap().len(), store.get("n-00000000").unwrap()), (KEPT, None));
        std::fs::write(store.0.join("n-99999999.json"), "{").unwrap();
        assert_eq!(store.newest().unwrap().map(|report| report.id), Some(format!("n-{KEPT:08}")));
    }

    #[test]
    fn a_torn_journal_line_does_not_hide_the_others() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(home.path(), "noite-0001");
        let event = Event { at: 1.0, key: "k1".into(), session: "a".into(), kind: Kind::Blocked { what: "eas".into(), detail: "eas build".into(), target: None } };
        journal.append(&event).unwrap();
        std::fs::OpenOptions::new().append(true).open(&journal.0).unwrap().write_all(b"{\"at\":2").unwrap();
        journal.append(&event).unwrap();
        assert_eq!(journal.events().unwrap(), vec![event.clone(), event]);
    }

    #[test]
    fn a_journal_that_cannot_be_written_says_where_and_one_set_aside_is_kept() {
        let home = tempfile::tempdir().unwrap();
        let journal = Journal::new(home.path(), "noite-0001");
        let event = Event { at: 1.0, key: "k1".into(), session: "a".into(), kind: Kind::Changed { id: "c".into(), answer: "B".into() } };
        assert_eq!(journal.set_aside().unwrap(), None);
        std::fs::create_dir_all(&journal.0).unwrap();
        assert!(journal.append(&event).unwrap_err().to_string().contains("noite-0001.jsonl"));
        assert!(!crate::block(home.path(), &night(), ("k1".into(), Member::default()), "eas", "eas build", None, 1.0));
        std::fs::remove_dir(&journal.0).unwrap();
        journal.append(&event).unwrap();
        let kept = journal.set_aside().unwrap().unwrap();
        assert_eq!((journal.events().unwrap(), Journal(kept).events().unwrap()), (Vec::new(), vec![event]));
    }

    #[test]
    fn report_ids_never_leave_the_folder() {
        assert!(valid_id("5f1c2d3e-aaaa"));
        for bad in ["", "curto", "../../segredo", "com espaço aqui"] { assert!(!valid_id(bad), "{bad}"); }
    }
}
