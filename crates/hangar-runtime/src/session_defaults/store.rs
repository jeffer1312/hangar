//! O padrão e as opções da abertura como estão no disco, para o lançador ler sem o estado do servidor.
use hangar_session_open_policy::{Defaults, SessionOptions};
use std::{collections::BTreeMap, io, path::Path};

pub fn path(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("session-defaults.json") }

/// A chave gravada para provedor, motor e conta do motor; `None` = combinação que não existe.
pub fn scope_key(provider: &str, engine: &str, engine_account: &str) -> Option<String> {
    if !["claude", "codex", "pi", "omp", "kimi", "antigravity", "opencode"].contains(&provider)
        || (provider != "claude" && (!engine.is_empty() || !engine_account.is_empty()))
        || (engine.is_empty() && !engine_account.is_empty()) { return None; }
    Some(serde_json::to_string(&(provider, engine, engine_account)).expect("strings"))
}

/// O padrão marcado para o escopo, que o lançador aplica ao que o pedido não disse.
pub fn saved(home: &Path, provider: &str, engine: &str, engine_account: &str) -> io::Result<Option<Defaults>> {
    let Some(key) = scope_key(provider, engine, engine_account) else { return Ok(None) };
    Ok(read(&path(home))?.remove(&key).flatten())
}

/// O arquivo lido; `None` = nunca gravado.
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match crate::runtime::queue::read_replaced(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn read(path: &Path) -> io::Result<BTreeMap<String, Option<Defaults>>> { Ok(read_json(path)?.unwrap_or_default()) }

pub fn options_path(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("session-options.json") }

/// As opções gravadas; `None` = nunca gravadas.
pub fn options(home: &Path) -> io::Result<Option<SessionOptions>> { read_json(&options_path(home)) }
