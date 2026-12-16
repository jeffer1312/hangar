//! O catálogo do Claude gravado em disco: sem ele, cada subida do servidor abre o CLI de novo em toda conta.
use super::{Cached, Models};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::Instant,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    home: PathBuf,
    signature: Vec<Option<Vec<u8>>>,
    models: Vec<serde_json::Value>,
    raw: Vec<serde_json::Value>,
}

impl Models {
    /// A primeira consulta traz o que foi gravado antes do último reinício do servidor.
    pub(super) fn load(&self, path: PathBuf) {
        let mut disk = self.disk.lock().unwrap();
        if disk.is_some() {
            return;
        }
        let saved: Vec<Saved> = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        *disk = Some(path);
        drop(disk);
        let mut cache = self.cache.lock().unwrap();
        for row in saved {
            cache.entry(("claude".into(), row.home)).or_insert(Cached {
                signature: row.signature,
                at: Instant::now(),
                models: row.models,
                raw: row.raw,
                version: String::new(),
                durable: true,
            });
        }
    }

    pub(super) fn save(&self, cache: &BTreeMap<(String, PathBuf), Cached>) {
        let Some(path) = self.disk.lock().unwrap().clone() else {
            return;
        };
        let rows: Vec<Saved> = cache
            .iter()
            .filter(|(_, row)| row.durable)
            .map(|((_, home), row)| Saved {
                home: home.clone(),
                signature: row.signature.clone(),
                models: row.models.clone(),
                raw: row.raw.clone(),
            })
            .collect();
        let written = serde_json::to_vec(&rows)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
                hangar_core::fs::atomic_write(&path, &bytes)
            });
        if let Err(error) = written {
            tracing::warn!(code = "model_catalog_write_failed", %error, "catálogo de modelos não gravado; a próxima subida do servidor consulta o CLI de novo");
        }
    }
}
