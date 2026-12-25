//! O catálogo do Claude gravado em disco: sem ele, cada subida do servidor abre o CLI de novo em toda conta.
use super::{Cached, Models, disk_path};
use crate::accounts::catalog::AccountService;
use std::{collections::BTreeMap, path::PathBuf, time::{Duration, Instant}};

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    home: PathBuf,
    signature: Vec<Option<Vec<u8>>>,
    models: Vec<serde_json::Value>,
    raw: Vec<serde_json::Value>,
}

pub(super) fn durable_count(cache: &BTreeMap<(String, PathBuf), Cached>) -> usize {
    cache.values().filter(|row| row.durable).count()
}

fn durable_rows(cache: &BTreeMap<(String, PathBuf), Cached>) -> Vec<Saved> {
    let mut rows: Vec<_> = cache.iter().filter(|(_, row)| row.durable).collect();
    // Da consulta mais antiga para a mais nova: `load` refaz a ordem pela posição.
    rows.sort_by_key(|(_, row)| row.at);
    rows.into_iter()
        .map(|((_, home), row)| Saved {
            home: home.clone(),
            signature: row.signature.clone(),
            models: row.models.clone(),
            raw: row.raw.clone(),
        })
        .collect()
}

impl Models {
    /// A primeira consulta traz o que foi gravado antes do último reinício do servidor.
    pub(super) fn load(&self, service: &AccountService) {
        self.disk.get_or_init(|| {
            let path = disk_path(service);
            let saved: Vec<Saved> = match std::fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                    tracing::warn!(code = "model_catalog_unreadable", %error, "catálogo de modelos gravado ilegível; as contas consultam o CLI de novo");
                    Vec::new()
                }),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(error) => {
                    tracing::warn!(code = "model_catalog_unreadable", %error, "catálogo de modelos gravado ilegível; as contas consultam o CLI de novo");
                    Vec::new()
                }
            };
            let mut cache = self.cache.lock().unwrap();
            let now = Instant::now();
            for (order, row) in (0u64..).zip(saved) {
                // A lista sai do `raw` de novo: a gravada por uma versão anterior não tem os campos que o servidor passou a ler.
                let models = super::parse("claude", &serde_json::json!({"models": &row.raw}), None).unwrap_or(row.models);
                cache.entry(("claude".into(), row.home)).or_insert(Cached {
                    signature: row.signature,
                    at: now + Duration::from_micros(order),
                    models,
                    raw: row.raw,
                    version: String::new(),
                    durable: true,
                });
            }
            path
        });
    }

    /// Copia e grava sob uma trava só de gravação: duas contas gravando juntas não deixam a cópia mais velha por
    /// último. A trava do cache fica presa só durante a cópia.
    pub(super) fn persist(&self) {
        let Some(path) = self.disk.get() else {
            return;
        };
        let _writing = self.writing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let rows = durable_rows(&self.cache.lock().unwrap());
        let written = serde_json::to_vec(&rows)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
                hangar_core::fs::atomic_write(path, &bytes)
            });
        if let Err(error) = written {
            // Sem a lista nova no disco, a velha não pode voltar no próximo reinício.
            match std::fs::remove_file(path) {
                Err(removal) if removal.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(code = "model_catalog_write_failed", %error, %removal, "catálogo de modelos não gravado nem apagado; o próximo reinício traz a lista anterior");
                }
                _ => tracing::warn!(code = "model_catalog_write_failed", %error, "catálogo de modelos não gravado; a próxima subida do servidor consulta o CLI de novo"),
            }
        }
    }
}
