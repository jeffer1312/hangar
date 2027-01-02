//! O que cada app fez, para a pessoa conferir depois, e o teto que segura um app preso em laço.
use std::collections::{HashMap, VecDeque};
use std::io::{self, Write as _};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

const KEEP: usize = 5_000;
const KEEP_FOR: u64 = 30 * 24 * 60 * 60;
/// A mesma leitura repetida neste intervalo é uma linha só: esperar uma sessão terminar chama a tool várias vezes.
const SAME_WITHIN: u64 = 10 * 60;
const TARGET_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Listed, Opened, Sent, Answered, Stopped, Closed, ReadSession, Searched, MemoryRead, MemorySaved, MemoryRemoved, Scheduled, Integration, Browser, Files,
    Whatsapp, Other,
    /// O teto segurou o app.
    Paused,
}

impl Action {
    fn repeats(self) -> bool {
        matches!(self, Self::Listed | Self::ReadSession | Self::Searched | Self::MemoryRead | Self::Browser | Self::Files | Self::Whatsapp | Self::Paused)
    }

    fn pace(self) -> Pace {
        match self {
            Self::Opened => Pace::Open,
            Self::Sent | Self::Answered | Self::Stopped | Self::Closed | Self::MemorySaved | Self::MemoryRemoved | Self::Scheduled => Pace::Write,
            // O que não se sabe o que faz conta como escrita.
            Self::Other => Pace::Write,
            _ => Pace::Call,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deed {
    pub id: u64,
    pub at: u64,
    /// O nome do app depois de `app:`: quem se desconecta e volta reencontra o que já fez.
    pub app: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub ok: bool,
}

pub(crate) struct History {
    path: PathBuf,
    deeds: VecDeque<Deed>,
    next: u64,
    /// O arquivo tem linha vencida ou cortada: sai na próxima gravação.
    stale: bool,
}

impl History {
    /// Linha ilegível fica de fora: uma gravação cortada não esconde as outras.
    pub fn load(path: PathBuf, now: u64) -> Self {
        let raw = hangar_core::fs::read_replaced_to_string(&path).unwrap_or_default();
        let deeds: VecDeque<Deed> = raw.lines().filter_map(|line| serde_json::from_str::<Deed>(line).ok()).filter(|deed| deed.at + KEEP_FOR > now).collect();
        let next = deeds.back().map_or(1, |deed| deed.id + 1);
        let stale = raw.lines().count() != deeds.len();
        Self { path, deeds, next, stale }
    }

    /// `false`: a mesma leitura de há pouco, que já está na lista.
    pub fn record(&mut self, app: &str, action: Action, target: Option<&str>, ok: bool, now: u64) -> io::Result<bool> {
        let target = target.map(|text| text.chars().take(TARGET_CHARS).collect::<String>());
        let last = self.deeds.iter().rev().find(|deed| deed.app == app);
        if action.repeats() && last.is_some_and(|deed| deed.action == action && deed.target == target && deed.ok == ok && deed.at + SAME_WITHIN > now) { return Ok(false); }
        let deed = Deed { id: self.next, at: now, app: app.to_owned(), action, target, ok };
        self.next += 1;
        let mut line = serde_json::to_vec(&deed).map_err(io::Error::other)?;
        line.push(b'\n');
        self.deeds.push_back(deed);
        if self.stale || self.deeds.len() > KEEP || !self.path.exists() {
            // Uma folga a cada corte, para não regravar o arquivo inteiro a cada linha.
            if self.deeds.len() > KEEP { self.deeds.drain(..KEEP / 10); }
            self.rewrite()?;
            self.stale = false;
        } else {
            std::fs::OpenOptions::new().append(true).open(&self.path)?.write_all(&line)?;
        }
        Ok(true)
    }

    fn rewrite(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() { std::fs::create_dir_all(parent)?; }
        let mut raw = Vec::new();
        for deed in &self.deeds {
            serde_json::to_writer(&mut raw, deed).map_err(io::Error::other)?;
            raw.push(b'\n');
        }
        hangar_core::fs::atomic_write(&self.path, &raw)
    }

    pub fn last(&self, app: &str) -> Option<u64> { self.deeds.iter().rev().find(|deed| deed.app == app).map(|deed| deed.id) }

    /// Da mais nova à mais velha, a partir da que vem antes de `before`.
    pub fn page(&self, app: &str, before: Option<u64>, limit: usize, now: u64) -> Vec<Deed> {
        self.deeds.iter().rev().filter(|deed| deed.app == app && deed.at + KEEP_FOR > now && before.is_none_or(|before| deed.id < before)).take(limit).cloned().collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pace { Call, Write, Open }

impl Pace {
    /// Quantos cabem em quantos segundos: bem acima do uso de uma pessoa conversando.
    fn room(self) -> (usize, u64) {
        match self { Self::Call => (120, 60), Self::Write => (30, 60), Self::Open => (20, 60 * 60) }
    }
}

#[derive(Default)]
pub(crate) struct Paces(HashMap<(String, Pace), VecDeque<u64>>);

impl Paces {
    /// `Err(segundos)`: quanto falta para caber mais um.
    pub fn take(&mut self, app: &str, action: Option<Action>, now: u64) -> Result<(), u64> {
        let pace = action.map_or(Pace::Call, Action::pace);
        let kinds = if pace == Pace::Call { vec![Pace::Call] } else { vec![Pace::Call, pace] };
        for kind in &kinds {
            let (room, span) = kind.room();
            let hits = self.0.entry((app.to_owned(), *kind)).or_default();
            while hits.front().is_some_and(|at| at + span <= now) { hits.pop_front(); }
            if hits.len() >= room { return Err(hits.front().map_or(span, |at| (at + span).saturating_sub(now)).max(1)); }
        }
        for kind in kinds { self.0.entry((app.to_owned(), kind)).or_default().push_back(now); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 10_000_000;

    fn history(dir: &tempfile::TempDir) -> History { History::load(dir.path().join("h.jsonl"), NOW) }

    #[test]
    fn a_repeated_reading_is_one_line_and_each_message_is_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(&dir);
        for at in [0, 50, 100] { history.record("muse", Action::ReadSession, Some("s"), true, NOW + at).unwrap(); }
        for at in [110, 120] { history.record("muse", Action::Sent, Some("s"), true, NOW + at).unwrap(); }
        history.record("muse", Action::ReadSession, Some("s"), true, NOW + 130).unwrap();
        let actions: Vec<Action> = history.page("muse", None, 10, NOW + 130).iter().map(|deed| deed.action).collect();
        assert_eq!(actions, [Action::ReadSession, Action::Sent, Action::Sent, Action::ReadSession]);
    }

    #[test]
    fn the_history_survives_a_restart_a_broken_line_and_pages_from_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let mut before = history(&dir);
        for name in ["a", "b", "c"] { before.record("muse", Action::Opened, Some(name), true, NOW).unwrap(); }
        before.record("grok-bot", Action::Opened, Some("dele"), true, NOW).unwrap();
        std::fs::OpenOptions::new().append(true).open(dir.path().join("h.jsonl")).unwrap().write_all(b"{\"id\":9,\n").unwrap();
        let after = history(&dir);
        let names = |deeds: Vec<Deed>| deeds.into_iter().filter_map(|deed| deed.target).collect::<Vec<_>>();
        let first = after.page("muse", None, 2, NOW);
        let last = first.last().unwrap().id;
        assert_eq!(names(first), ["c", "b"]);
        assert_eq!(names(after.page("muse", Some(last), 2, NOW)), ["a"]);
        assert!(after.page("muse", None, 10, NOW + KEEP_FOR).is_empty(), "passou de trinta dias");
    }

    #[test]
    fn what_expired_leaves_the_disk_on_the_next_line() {
        let dir = tempfile::tempdir().unwrap();
        history(&dir).record("muse", Action::Opened, Some("antiga"), true, NOW).unwrap();
        let later = NOW + KEEP_FOR;
        let mut again = History::load(dir.path().join("h.jsonl"), later);
        again.record("muse", Action::Opened, Some("nova"), true, later).unwrap();
        let raw = std::fs::read_to_string(dir.path().join("h.jsonl")).unwrap();
        assert!(raw.contains("nova") && !raw.contains("antiga"), "{raw}");
    }

    #[test]
    fn the_oldest_leave_when_it_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(&dir);
        history.deeds = (1..=KEEP as u64).map(|id| Deed { id, at: NOW, app: "muse".into(), action: Action::Sent, target: None, ok: true }).collect();
        history.next = KEEP as u64 + 1;
        history.record("muse", Action::Sent, None, true, NOW).unwrap();
        let reopened = self::history(&dir);
        assert_eq!((reopened.deeds.len(), reopened.next), (KEEP + 1 - KEEP / 10, KEEP as u64 + 2));
    }

    #[test]
    fn a_loop_is_held_and_released_and_one_app_does_not_hold_another() {
        let mut paces = Paces::default();
        let (room, span) = Pace::Open.room();
        for _ in 0..room { paces.take("muse", Some(Action::Opened), NOW).unwrap(); }
        assert_eq!(paces.take("muse", Some(Action::Opened), NOW + 10), Err(span - 10));
        assert_eq!(paces.take("muse", Some(Action::ReadSession), NOW + 10), Ok(()), "ler continua");
        assert_eq!(paces.take("grok-bot", Some(Action::Opened), NOW + 10), Ok(()));
        assert_eq!(paces.take("muse", Some(Action::Opened), NOW + span), Ok(()));
    }
}
