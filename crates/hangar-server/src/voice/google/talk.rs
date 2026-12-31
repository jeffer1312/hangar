//! A conversa da chamada enquanto ela corre, pelo transcript que o `agy` grava.
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

use hangar_antigravity::{Account, paths};
use hangar_transcript::agy_voice::{self, Talker as Speaker};
use hangar_voice::google::{TalkLine, Talker};

const EVERY: Duration = Duration::from_secs(1);

/// Manda cada linha nova até a chamada acabar. Transcript que não se lê deixa os bastidores vazios e não derruba nada.
pub(super) async fn follow(mut tail: Tail, told: async_channel::Sender<TalkLine>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let read = tokio::task::spawn_blocking(move || { let lines = tail.read(); (tail, lines) }).await;
        let Ok((next, lines)) = read else { crate::voice::log("google talk reader failed"); return };
        tail = next;
        let lines = match lines {
            Ok(lines) => lines,
            Err(error) => { crate::voice::log(format!("google talk unreadable kind={:?}", error.kind())); return; }
        };
        for line in lines { if told.try_send(line).is_err() { return; } }
    }
}

/// O transcript da conversa digitada em `workspace` desde `since_ms`, lido até onde já tem linha inteira.
pub(super) struct Tail { home: PathBuf, workspace: PathBuf, since_ms: u64, path: Option<PathBuf>, at: u64, talking: bool }

impl Tail {
    pub(super) fn new(home: PathBuf, workspace: PathBuf, since_ms: u64) -> Self { Self { home, workspace, since_ms, path: None, at: 0, talking: false } }

    pub(super) fn read(&mut self) -> std::io::Result<Vec<TalkLine>> {
        if self.path.is_none() {
            let account = Account::default();
            self.path = paths::conversation_in_workspace(&account, &self.home, &self.workspace, self.since_ms)
                .and_then(|conversation| account.transcript_path(&self.home, &conversation));
        }
        let Some(path) = &self.path else { return Ok(Vec::new()) };
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        file.seek(SeekFrom::Start(self.at))?;
        let mut fresh = Vec::new();
        file.read_to_end(&mut fresh)?;
        let whole = fresh.iter().rposition(|byte| *byte == b'\n').map_or(0, |end| end + 1);
        self.at += whole as u64;
        let mut lines = Vec::new();
        for entry in String::from_utf8_lossy(&fresh[..whole]).lines() {
            for line in agy_voice::talk_lines(entry) {
                // Antes da primeira fala, o modelo só respondeu à abertura.
                self.talking |= line.who != Speaker::Agent;
                if !self.talking { continue; }
                let who = match line.who { Speaker::Person => Talker::Person, Speaker::Voice => Talker::Voice, Speaker::Agent => Talker::Agent };
                lines.push(TalkLine { who, text: line.text, at: line.at_ms });
            }
        }
        Ok(lines)
    }
}
