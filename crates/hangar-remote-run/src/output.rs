//! A saída do comando em disco: registros de canal, tamanho e bytes, na ordem em que saíram. Uma posição só diz até
//! onde a origem leu.
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel { Out, Err }

const HEADER: usize = 5;
/// Linha maior que isto vai em mais de um registro.
const MAX_RECORD: usize = 64 * 1024;

pub struct Log(Mutex<File>);

impl Log {
    pub fn create(path: &Path) -> io::Result<Self> {
        File::options().create(true).append(true).open(path).map(|file| Self(Mutex::new(file)))
    }

    pub fn write(&self, channel: Channel, bytes: &[u8]) -> io::Result<()> {
        for part in bytes.chunks(MAX_RECORD) {
            let mut record = Vec::with_capacity(HEADER + part.len());
            record.push(channel as u8);
            record.extend_from_slice(&(part.len() as u32).to_le_bytes());
            record.extend_from_slice(part);
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).write_all(&record)?;
        }
        Ok(())
    }

    /// Copia `from` linha a linha, para um caminho nunca ficar cortado entre dois registros.
    pub fn drain(&self, channel: Channel, from: impl Read, mut seen: impl FnMut(&str)) -> io::Result<()> {
        let mut reader = BufReader::new(from);
        let mut line = Vec::new();
        while (&mut reader).take(MAX_RECORD as u64).read_until(b'\n', &mut line)? > 0 {
            self.write(channel, &line)?;
            seen(&String::from_utf8_lossy(&line));
            line.clear();
        }
        Ok(())
    }
}

/// Os registros inteiros a partir de `from`, até `max` bytes, e a posição seguinte.
pub fn read(path: &Path, from: u64, max: usize) -> io::Result<(Vec<u8>, u64)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), from)),
        Err(error) => return Err(error),
    };
    file.seek(SeekFrom::Start(from))?;
    let mut raw = Vec::new();
    file.take(max as u64).read_to_end(&mut raw)?;
    let whole = decode(&raw).1;
    raw.truncate(whole);
    Ok((raw, from + whole as u64))
}

/// Os registros de `raw` e quantos bytes eles ocupam; o pedaço final ainda incompleto fica de fora.
pub fn decode(raw: &[u8]) -> (Vec<(Channel, &[u8])>, usize) {
    let (mut records, mut at) = (Vec::new(), 0);
    while let Some(header) = raw.get(at..at + HEADER) {
        let size = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
        let Some(bytes) = raw.get(at + HEADER..at + HEADER + size) else { break };
        records.push((if header[0] == Channel::Out as u8 { Channel::Out } else { Channel::Err }, bytes));
        at += HEADER + size;
    }
    (records, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_in_pieces_neither_loses_nor_repeats() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output");
        assert_eq!(read(&path, 0, 100).unwrap(), (Vec::new(), 0));
        let log = Log::create(&path).unwrap();
        let mut lines = Vec::new();
        log.drain(Channel::Out, &b"um\ndois\nsem fim"[..], |line| lines.push(line.to_owned())).unwrap();
        log.write(Channel::Err, b"erro\n").unwrap();
        assert_eq!(lines, ["um\n", "dois\n", "sem fim"]);
        let (mut from, mut all) = (0, Vec::new());
        loop {
            // Menor que dois registros: cada leitura para no último inteiro.
            let (raw, next) = read(&path, from, 14).unwrap();
            if next == from { break; }
            all.extend(decode(&raw).0.into_iter().map(|(channel, bytes)| (channel, String::from_utf8(bytes.to_vec()).unwrap())));
            from = next;
        }
        assert_eq!(all, [(Channel::Out, "um\n".into()), (Channel::Out, "dois\n".into()), (Channel::Out, "sem fim".into()), (Channel::Err, "erro\n".into())]);
    }
}
