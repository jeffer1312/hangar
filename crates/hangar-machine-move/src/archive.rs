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
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl ArchiveError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsafe { .. } => "machine_move_archive_unsafe_entry",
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
    let written = (|| {
        let mut builder = tar::Builder::new(Hashing { file: File::create(dest)?, hash: Sha256::new(), bytes: 0 });
        for (name, source) in files {
            if relative(name).is_none_or(|path| path.as_os_str().is_empty()) { return Err(refuse(name, "caminho inválido")); }
            if !fs::symlink_metadata(source)?.is_file() { return Err(refuse(name, "não é arquivo comum")); }
            let file = File::open(source)?;
            let len = file.metadata()?.len();
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(len);
            header.set_mode(0o644);
            builder.append_data(&mut header, name, file.take(len))?;
        }
        let out = builder.into_inner()?;
        out.file.sync_all()?;
        Ok(Packed { sha256: out.hash.hex(), bytes: out.bytes })
    })();
    if written.is_err() { let _ = fs::remove_file(dest); }
    written
}

/// Extrai numa pasta nova (`dest` não pode existir, então nada nela é atalho) e devolve os
/// arquivos extraídos. Falha apaga a pasta.
pub fn unpack(archive: &Path, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    let mut tar = tar::Archive::new(File::open(archive)?);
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

/// SHA-256 do arquivo inteiro, lido em fluxo.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 { break; }
        hash.update(&buffer[..read]);
    }
    Ok(hash.hex())
}
