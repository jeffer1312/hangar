//! Leitura de um arquivo de linhas do fim para o começo.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

#[cfg(test)]
thread_local! {
    /// Bytes lidos por `Backward` nesta thread.
    pub(crate) static READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// As linhas do arquivo, da última à primeira.
pub struct Backward<'a> {
    file: &'a File,
    /// Onde `buffer` começa no arquivo.
    start: u64,
    pub buffer: Vec<u8>,
    /// Bytes lidos do arquivo.
    pub read: u64,
}

impl<'a> Backward<'a> {
    pub fn new(file: &'a File, end: u64) -> Self {
        Self { file, start: end, buffer: Vec::new(), read: 0 }
    }

    /// O começo da linha que termina em `end`, com ela em `buffer[..]` a partir do índice devolvido. Nada antes de
    /// `floor`, que é começo de linha, é lido.
    ///
    /// # Errors
    /// A leitura que falha, inclusive a do arquivo encurtado no meio dela.
    pub fn line_before(&mut self, end: u64, floor: u64) -> std::io::Result<(u64, usize)> {
        match end.checked_sub(self.start).and_then(|kept| usize::try_from(kept).ok()).filter(|kept| *kept <= self.buffer.len()) {
            Some(kept) => self.buffer.truncate(kept),
            None => (self.start, self.buffer) = (end, Vec::new()),
        }
        loop {
            // O último byte é o `\n` da própria linha.
            let inside = &self.buffer[..self.buffer.len().saturating_sub(1)];
            if let Some(at) = memchr::memrchr(b'\n', inside) {
                return Ok((self.start + at as u64 + 1, at + 1));
            }
            if self.start <= floor {
                return Ok((self.start, 0));
            }
            // O bloco dobra: a linha enorme não é copiada de novo a cada pedaço.
            let block = self.read.clamp(64 * 1024, 1 << 20).max(self.buffer.len() as u64).min(self.start - floor);
            let mut bytes = vec![0; block as usize];
            self.file.seek(SeekFrom::Start(self.start - block))?;
            self.file.read_exact(&mut bytes)?;
            bytes.append(&mut self.buffer);
            self.buffer = bytes;
            self.start -= block;
            self.read += block;
            #[cfg(test)]
            READ.with(|total| total.set(total.get() + block));
        }
    }
}
