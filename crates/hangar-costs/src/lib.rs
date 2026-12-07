//! Custos e uso: leitores dos transcripts, índice incremental próprio e relatórios.
#![forbid(unsafe_code)]

pub mod accumulator;
pub mod areas;
pub mod claude;
pub mod codex;
pub mod collect;
pub mod fx;
pub mod index;
pub mod origins;
pub mod pricing;
pub mod pricing_refresh;
pub mod py;
pub mod report_costs;
pub mod report_uso;
pub mod rows;
pub mod session_cost;
pub mod simple;
pub mod uso_rules;
pub mod week;

use std::any::Any;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use hangar_transcript::py::{py_str, truthy};
use indexmap::IndexMap;
use serde_json::Value;

use crate::collect::CollectError;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct CacheKey {
    pub data_version: u64,
    pub pricing_generation: u64,
    pub area_signature: String,
    pub labels: Vec<(String, String)>,
    pub route: Vec<String>,
}

#[derive(Default)]
pub struct ReportCache {
    entries: Mutex<IndexMap<CacheKey, Arc<dyn Any + Send + Sync>>>,
}

impl ReportCache {
    pub fn get<T: Any + Send + Sync>(&self, key: &CacheKey) -> Option<Arc<T>> {
        let mut entries = self.entries.lock().unwrap();
        let value = entries.shift_remove(key)?;
        entries.insert(key.clone(), value.clone());
        value.downcast().ok()
    }

    pub fn insert<T: Any + Send + Sync>(&self, key: CacheKey, value: Arc<T>) {
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|old, _| old.data_version == key.data_version);
        entries.shift_remove(&key);
        entries.insert(key, value);
        while entries.len() > 8 {
            entries.shift_remove_index(0);
        }
    }

    pub fn keys(&self) -> Vec<CacheKey> {
        self.entries.lock().unwrap().keys().cloned().collect()
    }
}

/// Lê `accountUuid` e `emailAddress` do `.claude.json` da pasta de configuração ou da home.
pub fn account_info(
    config: &Path,
    home: &Path,
    fallback: &str,
) -> Result<(String, String), CollectError> {
    for file in [config.join(".claude.json"), home.join(".claude.json")] {
        let Ok(bytes) = fs::read(file) else { continue };
        let Ok(Value::Object(data)) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(oauth) = data.get("oauthAccount").filter(|v| truthy(Some(v))) else {
            continue;
        };
        // Estrutura inválida não é ausência de conta: a fonte anterior também recusava essa leitura.
        let oauth = oauth.as_object().ok_or(CollectError::NoScopes)?;
        let Some(uuid) = oauth.get("accountUuid").filter(|v| truthy(Some(v))) else {
            continue;
        };
        let label = match oauth.get("emailAddress").filter(|v| truthy(Some(v))) {
            Some(email) => email.as_str().ok_or(CollectError::NoScopes)?,
            None => fallback,
        };
        return Ok((py_str(uuid), label.to_owned()));
    }
    Ok((fallback.to_owned(), fallback.to_owned()))
}

/// Mapa `conversationId -> workspace` extraído do `history.jsonl` do Antigravity.
pub fn antigravity_workspaces(history: &Path) -> std::io::Result<HashMap<String, String>> {
    let raw = match fs::read(history) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(e),
    };
    Ok(raw
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter_map(|v| {
            let id = v["conversationId"]
                .as_str()
                .filter(|id| !id.is_empty())?
                .to_owned();
            let workspace = v["workspace"]
                .as_str()
                .filter(|w| !w.is_empty())?
                .to_owned();
            Some((id, workspace))
        })
        .collect())
}
