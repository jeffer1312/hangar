//! Cursor exclusivo da coleta, sem usar o progresso do indexador.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use hangar_core::line_reader::{Line, next_line};
use hangar_runtime_queue::{DispatchCursor, ReceiptIndex};
use hangar_transcript::Provider;
use hangar_transcript::terminal_input::{TerminalInput, terminal_input};

#[derive(Default)]
pub(super) struct Reader {
    cursor: Option<DispatchCursor>,
    epoch: u64,
    size: u64,
    replaced: bool,
}

impl Reader {
    // Só a abertura de uma vida nova autoriza começar no zero antes de a conversa ter nome.
    pub(super) fn fresh_antigravity(&mut self, conversation: &str, path: &Path, epoch: u64, started: std::time::SystemTime) -> bool {
        if !std::fs::metadata(path).and_then(|m| m.created()).is_ok_and(|born| born >= started) { return false; }
        let Ok(cursor) = ReceiptIndex::new("antigravity", conversation).capture(Path::new("")) else { return false };
        self.epoch = epoch;
        self.cursor = Some(cursor);
        true
    }

    pub(super) fn has_initial(&self, path: &Path, mark: u64) -> bool {
        self.size > 0 && hangar_transcript::history::last_event_before(
            Provider::Claude, path, self.size.saturating_sub(256 * 1024), self.size,
            |ev| ev.text.as_deref().is_some_and(|text| super::ledger::fingerprint(text) == mark),
        ).is_ok_and(|event| event.is_some())
    }

    pub(super) fn read(&mut self, provider: Provider, conversation: &str, path: &Path, epoch: u64)
        -> io::Result<Vec<(u64, TerminalInput)>> {
        if self.epoch == epoch && self.cursor.as_ref().is_some_and(|c| c.conversation == conversation)
            && std::fs::metadata(path).is_ok_and(|m| m.len() == self.size) { return Ok(Vec::new()); }
        let index = ReceiptIndex::new(provider.as_str(), conversation);
        let end = index.capture(path)?;
        if end.file_identity.is_none() && self.cursor.as_ref().is_some_and(|p| p.file_identity.is_some()) {
            self.replaced = true;
        }
        let Some(previous) = self.cursor.as_ref().filter(|p| !self.replaced && self.epoch == epoch && p.conversation == conversation
            && (p.file_identity == end.file_identity || p.absent_since.is_some()) && self.size <= end.offset) else {
            if end.file_identity.is_some() { self.replaced = false; }
            self.epoch = epoch;
            self.size = end.offset;
            self.cursor = Some(end);
            return Ok(Vec::new());
        };
        if end.offset == self.size { return Ok(Vec::new()); }
        let mut file = File::open(path)?;
        let mut offset = previous.offset;
        if anchor(&mut file, offset)? != previous.anchor {
            self.size = end.offset;
            self.cursor = Some(end);
            return Ok(Vec::new());
        }
        let mut reader = BufReader::new((&mut file).take(end.offset - offset));
        let mut raw = Vec::new();
        let mut inputs = Vec::new();
        while offset < end.offset {
            let start = offset;
            match next_line(&mut reader, &mut raw, 1024 * 1024)? {
                Line::Full => offset += raw.len() as u64,
                Line::Partial => break,
                Line::Skipped(size) => { offset += size; continue; }
            }
            if let Some(row) = hangar_transcript::decode_line(&raw)
                && let Some(input) = terminal_input(provider, conversation, &row)
            {
                inputs.push((start, input));
            }
        }
        // O arquivo pode ter sido substituído durante a leitura.
        let check = index.capture(path)?;
        if check.file_identity != end.file_identity || check.offset < end.offset || anchor(&mut file, end.offset)? != end.anchor {
            self.cursor = None;
            return Ok(Vec::new());
        }
        let mut cursor = end;
        self.size = cursor.offset;
        cursor.offset = offset;
        cursor.anchor = anchor(&mut file, offset)?;
        self.cursor = Some(cursor);
        Ok(inputs)
    }
}

fn anchor(file: &mut File, offset: u64) -> io::Result<String> {
    let mut bytes = [0; 256];
    let size = offset.min(bytes.len() as u64);
    file.seek(SeekFrom::Start(offset - size))?;
    file.read_exact(&mut bytes[..size as usize])?;
    Ok(sha1_smol::Sha1::from(&bytes[..size as usize]).digest().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_terminal_file_cursor() {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        let row = |id| format!("{}\n", serde_json::json!({"type":"user","uuid":id,"sessionId":"c","message":{"content":"oi"}}));
        file.write_all(row("history").as_bytes()).unwrap();
        let mut reader = Reader::default();
        let read = |reader: &mut Reader, epoch| reader.read(Provider::Claude, "c", &path, epoch).unwrap();
        assert!(read(&mut reader, 1).is_empty());
        file.write_all(row("one").trim_end().as_bytes()).unwrap();
        assert!(read(&mut reader, 1).is_empty());
        file.write_all(b"\n").unwrap();
        assert_eq!(read(&mut reader, 1).len(), 1);
        assert!(read(&mut reader, 1).is_empty());
        file.write_all(row("off").as_bytes()).unwrap();
        assert!(read(&mut reader, 3).is_empty());
        std::fs::write(&path, row("replacement")).unwrap();
        assert!(read(&mut reader, 3).is_empty());
        assert!(read(&mut Reader::default(), 3).is_empty());
        drop(file);
        std::fs::remove_file(&path).unwrap();
        assert!(read(&mut reader, 3).is_empty());
        std::fs::write(&path, row("history-again")).unwrap();
        assert!(read(&mut reader, 3).is_empty());
    }

    #[test]
    fn message_source_terminal_antigravity_first_prompt_before_adoption() {
        use std::time::{Duration, SystemTime};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript_full.jsonl");
        let row = serde_json::json!({"type":"USER_INPUT","source":"USER_EXPLICIT","step_index":0,"content":"oi"});
        std::fs::write(&path, format!("{row}\n")).unwrap();
        let born = std::fs::metadata(&path).unwrap().created().unwrap();
        let mut reader = Reader::default();
        assert!(!reader.fresh_antigravity("id", &path, 1, born + Duration::from_secs(1)));
        let mut restored = Reader::default();
        assert!(restored.read(Provider::Antigravity, "id", &path, 1).unwrap().is_empty());
        assert!(reader.fresh_antigravity("id", &path, 1, SystemTime::UNIX_EPOCH));
        assert_eq!(reader.read(Provider::Antigravity, "id", &path, 1).unwrap().len(), 1);
        assert!(reader.read(Provider::Antigravity, "id", &path, 1).unwrap().is_empty());
    }
}
