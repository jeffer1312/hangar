//! Pacote `tar` em disco, montado e lido em fluxo; só arquivo comum e pasta.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("entrada recusada {entry:?}: {reason}")]
    Unsafe { entry: String, reason: &'static str },
    #[error("o pacote não confere com o sha256 enviado")]
    Mismatch,
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl ArchiveError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsafe { .. } => "machine_move_archive_unsafe_entry",
            Self::Mismatch => "machine_move_package_hash_mismatch",
            Self::Io(_) => "machine_move_archive_io",
        }
    }
}

fn refuse(entry: &str, reason: &'static str) -> ArchiveError { ArchiveError::Unsafe { entry: entry.into(), reason } }

/// Caminho relativo só com nomes comuns; vazio é a própria raiz. `\` e `:` mudariam o
/// sentido no Windows (separador, unidade, fluxo alternativo).
pub fn relative(raw: &str) -> Option<PathBuf> {
    if raw.starts_with('/') || raw.contains(['\\', ':', '\0']) { return None; }
    let mut path = PathBuf::new();
    for part in raw.split('/').filter(|part| !part.is_empty() && *part != ".") {
        if part == ".." { return None; }
        path.push(part);
    }
    Some(path)
}

/// O que passa pelo arquivo é somado no caminho: o pacote não é relido para o sha256.
struct Hashing { file: File, hash: Sha256, bytes: u64 }

impl Hashing {
    fn create(dest: &Path) -> io::Result<Self> { Ok(Self { file: File::create(dest)?, hash: Sha256::new(), bytes: 0 }) }

    fn finish(self) -> Result<Packed, ArchiveError> {
        self.file.sync_all()?;
        Ok(Packed { sha256: self.hash.hex(), bytes: self.bytes })
    }
}

impl Write for Hashing {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { self.file.flush() }
}

/// Monta o pacote em `dest` com cada `(caminho no pacote, arquivo no disco)`.
pub fn pack(dest: &Path, files: &[(&str, &Path)]) -> Result<Packed, ArchiveError> {
    cleaned(dest, || append(Hashing::create(dest)?, files)?.finish())
}

/// O `pack` compactado, para quem recebe em partes. O checksum do zstd confere o conteúdo na extração.
pub fn pack_compressed(dest: &Path, files: &[(&str, &Path)]) -> Result<Packed, ArchiveError> {
    cleaned(dest, || {
        let mut encoder = zstd::stream::write::Encoder::new(Hashing::create(dest)?, zstd::DEFAULT_COMPRESSION_LEVEL)?;
        encoder.include_checksum(true)?;
        append(encoder, files)?.finish()?.finish()
    })
}

fn cleaned(dest: &Path, write: impl FnOnce() -> Result<Packed, ArchiveError>) -> Result<Packed, ArchiveError> {
    let written = write();
    if written.is_err() { let _ = fs::remove_file(dest); }
    written
}

fn append<W: Write>(out: W, files: &[(&str, &Path)]) -> Result<W, ArchiveError> {
    let mut builder = tar::Builder::new(out);
    for (name, source) in files {
        if relative(name).is_none_or(|path| path.as_os_str().is_empty()) { return Err(refuse(name, "caminho inválido")); }
        if !fs::symlink_metadata(source)?.is_file() { return Err(refuse(name, "não é arquivo comum")); }
        let file = File::open(source)?;
        let len = file.metadata()?.len();
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(len);
        header.set_mode(0o644);
        let mut source = file.take(len);
        builder.append_data(&mut header, name, &mut source)?;
        // O arquivo que encolhe durante a leitura desalinharia as entradas seguintes.
        if source.limit() > 0 { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("{name} encolheu durante a cópia")).into()); }
    }
    Ok(builder.into_inner()?)
}

/// As partes numeradas de um pacote compactado, lidas em seguida como um arquivo só e somadas no caminho.
struct Parts { dir: PathBuf, next: u32, count: u32, open: Option<File>, hash: Sha256 }

impl Parts {
    fn new(dir: &Path, count: u32) -> Self { Self { dir: dir.to_owned(), next: 0, count, open: None, hash: Sha256::new() } }
}

pub fn part_path(dir: &Path, part: u32) -> PathBuf { dir.join(format!("{part:05}")) }

/// As `count` partes estão em `dir` e somam `bytes`.
pub fn parts_arrived(dir: &Path, count: u32, bytes: u64) -> bool {
    let sizes = (0..count).try_fold(0u64, |total, part| fs::metadata(part_path(dir, part)).map(|meta| total + meta.len()));
    count > 0 && sizes.is_ok_and(|total| total == bytes)
}

impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() { return Ok(0); }
        loop {
            if let Some(file) = &mut self.open {
                let n = file.read(buf)?;
                if n > 0 {
                    self.hash.update(&buf[..n]);
                    return Ok(n);
                }
            }
            if self.next == self.count { return Ok(0); }
            self.open = Some(File::open(part_path(&self.dir, self.next))?);
            self.next += 1;
        }
    }
}

/// O teto do conteúdo aberto: o do que vai, com folga para o manifesto, que leva a fila e o resumo.
const MAX_OPENED: u64 = crate::intake::MAX_WHOLE_BYTES + 64 * 1024 * 1024;

/// Pacote pequeno que abre enorme acaba em erro, não no disco cheio.
struct Capped<R> { source: R, left: u64 }

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.left = self.left.checked_sub(n as u64).ok_or_else(|| io::Error::other("o conteúdo do pacote passa do teto"))?;
        Ok(n)
    }
}

/// Extrai numa pasta nova (`dest` não pode existir, então nada nela é atalho) e devolve os
/// arquivos extraídos. Falha apaga a pasta.
pub fn unpack(archive: &Path, dest: &Path) -> Result<Vec<String>, ArchiveError> { extract(File::open(archive)?, dest) }

/// O `unpack` do pacote compactado que chegou em `count` partes na pasta `dir`, conferido inteiro por `sha256`.
pub fn unpack_parts(dir: &Path, count: u32, sha256: &str, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    let mut decoder = zstd::stream::read::Decoder::new(Parts::new(dir, count))?;
    let files = extract(Capped { source: &mut decoder, left: MAX_OPENED }, dest)?;
    if decoder.finish().into_inner().hash.hex() == sha256 { return Ok(files); }
    let _ = fs::remove_dir_all(dest);
    Err(ArchiveError::Mismatch)
}

fn extract(source: impl Read, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    let mut tar = tar::Archive::new(source);
    if let Some(parent) = dest.parent() { fs::create_dir_all(parent)?; }
    fs::create_dir(dest)?;
    let mut files = Vec::new();
    let result = (|| {
        for entry in tar.entries()? {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            if matches!(kind, tar::EntryType::XGlobalHeader | tar::EntryType::XHeader) { continue; }
            let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let rel = std::str::from_utf8(&entry.path_bytes()).ok().and_then(relative)
                .ok_or_else(|| refuse(&raw, "caminho inválido"))?;
            let target = dest.join(&rel);
            if kind.is_dir() {
                fs::create_dir_all(&target)?;
            } else if kind.is_file() && !rel.as_os_str().is_empty() {
                if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
                let mut out = OpenOptions::new().write(true).create_new(true).open(&target)?;
                io::copy(&mut entry, &mut out)?;
                files.push(rel.to_string_lossy().replace('\\', "/"));
            } else {
                return Err(refuse(&raw, "tipo de entrada recusado"));
            }
        }
        // O `tar` acaba antes do fim do arquivo: o checksum do zstd só é conferido lendo o resto.
        io::copy(&mut tar.into_inner(), &mut io::sink())?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(dest);
        return Err(error);
    }
    Ok(files)
}

/// SHA-256 em fluxo, em hexadecimal minúsculo: o do pacote montado, recebido ou lido do disco.
pub struct Sha256(ring::digest::Context);

impl Sha256 {
    pub fn new() -> Self { Self(ring::digest::Context::new(&ring::digest::SHA256)) }
    pub fn update(&mut self, data: &[u8]) { self.0.update(data); }
    pub fn hex(self) -> String { self.0.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect() }
}

impl Default for Sha256 {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_over_the_ceiling_is_an_error_and_at_the_ceiling_is_not() {
        let read = |left| io::copy(&mut Capped { source: io::repeat(7).take(1000), left }, &mut io::sink());
        assert_eq!(read(1000).unwrap(), 1000);
        assert!(read(999).is_err());
    }
}
