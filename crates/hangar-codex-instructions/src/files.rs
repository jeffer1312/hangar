//! Leitura dos arquivos que a integração do Codex guarda.
use crate::Error;
use serde_json::{Value, json};
use std::{fs, io, path::Path};

pub fn read(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if path.is_symlink() {Err(Error::Invalid(format!("Link sem destino: {}",path.display())))}
            else {Ok(None)}
        },
        Err(e) => Err(e.into()),
    }
}

pub fn object(path: &Path) -> Result<Value, Error> {
    match read(path)? {
        None => Ok(json!({})),
        Some(raw) => {
            let invalid = || Error::Invalid(format!("Objeto JSON esperado em {}", path.display()));
            let value = hangar_core::orq_codec::body::parse(&raw).map_err(|_| invalid())?;
            if value.is_object() { Ok(value) }
            else { hangar_core::orq_codec::codec::discard(value); Err(invalid()) }
        },
    }
}
