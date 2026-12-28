//! A entrada `hangar-computer-control` no `opencode.json(c)` global, ao lado das entradas do Claude.
//! O `mcp-register` cria a pasta e o arquivo com o MCP do Hangar; aqui só se toca no arquivo quando ele
//! já existe (ou a pasta existe), e um arquivo com comentários JSONC fica como está para não perdê-los.
use std::path::{Path, PathBuf};

use hangar_core::warn_cause::WarnCause;
use serde_json::{Map, Value, json};

use crate::writer::update;
use crate::{Error, NAME, Paths};

/// O arquivo existente (`opencode.json` ou `opencode.jsonc`) ou o `.json` a criar, quando a pasta do
/// OpenCode já existe; `None` quando ela nem existe.
pub(crate) fn file(paths: &Paths) -> Option<PathBuf> {
    if let Some(exact) = paths.opencode_config.as_ref().filter(|path| path.is_absolute()) {
        let parent_exists = exact.parent().is_some_and(Path::is_dir);
        return (exact.exists() || parent_exists).then(|| exact.clone());
    }
    let dir = paths.opencode_dir();
    if !dir.is_dir() {
        return None;
    }
    for name in ["opencode.json", "opencode.jsonc"] {
        let candidate = dir.join(name);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    Some(dir.join("opencode.json"))
}

fn read_config(path: &Path, bytes: Option<&[u8]>) -> Result<Option<Map<String, Value>>, Error> {
    let Some(bytes) = bytes else { return Ok(Some(Map::new())) };
    let text = std::str::from_utf8(bytes).map_err(|_| invalid(path, "o arquivo não é texto UTF-8"))?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Some(Map::new()));
    }
    if hangar_core::jsonc::has_comments(text) {
        return Ok(None);
    }
    match hangar_core::jsonc::parse(text) {
        Some(Value::Object(data)) => Ok(Some(data)),
        _ => Err(invalid(path, "JSONC inválido")),
    }
}

fn invalid(path: &Path, detail: &str) -> Error {
    Error::read(path, "json_invalid", format!("{}: {detail}", path.display()), WarnCause::new("json_invalid"))
}

fn servers_mut<'a>(data: &'a mut Map<String, Value>, path: &Path) -> Result<&'a mut Map<String, Value>, Error> {
    let mcp = data.entry("mcp").or_insert_with(|| json!({}));
    let Value::Object(mcp) = mcp else { return Err(invalid(path, "mcp não é um objeto")) };
    let servers = mcp.entry("servers").or_insert_with(|| json!({}));
    match servers {
        Value::Object(servers) => Ok(servers),
        _ => Err(invalid(path, "mcp.servers não é um objeto")),
    }
}

fn environment(env: &Map<String, Value>) -> Map<String, Value> {
    env.iter()
        .filter(|(_, value)| value.as_str().is_some_and(|text| !text.is_empty()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Grava (ou atualiza) a entrada local com o comando e o ambiente dados, preservando as opções que a
/// pessoa pôs no servidor (`disabled`, `timeout`…). `Ok(false)` quando nada mudou.
pub(crate) fn set(paths: &Paths, command: &str, env: &Map<String, Value>) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    let environment = environment(env);
    update(&file, true, |bytes| {
        let Some(mut data) = read_config(&file, bytes)? else { return Ok(None) };
        let servers = servers_mut(&mut data, &file)?;
        let mut wanted = match servers.get(NAME) {
            Some(Value::Object(old)) => old.clone(),
            _ => Map::new(),
        };
        for key in ["url", "headers", "oauth"] {
            wanted.remove(key);
        }
        wanted.insert("type".into(), json!("local"));
        wanted.insert("command".into(), json!([command]));
        if environment.is_empty() {
            wanted.remove("environment");
        } else {
            wanted.insert("environment".into(), Value::Object(environment.clone()));
        }
        if servers.get(NAME) == Some(&Value::Object(wanted.clone())) {
            return Ok(None);
        }
        servers.insert(NAME.into(), Value::Object(wanted));
        Ok(Some(data))
    })
}

pub(crate) fn remove(paths: &Paths) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    update(&file, false, |bytes| {
        let Some(mut data) = read_config(&file, bytes)? else { return Ok(None) };
        let Some(Value::Object(mcp)) = data.get_mut("mcp") else { return Ok(None) };
        let Some(Value::Object(servers)) = mcp.get_mut("servers") else { return Ok(None) };
        Ok(servers.remove(NAME).is_some().then_some(data))
    })
}

/// Leva o env do Jev à entrada existente, sem criá-la. `Ok(false)` quando nada mudou.
pub(crate) fn sync_jev(paths: &Paths, jev: &Map<String, Value>) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    update(&file, true, |bytes| {
        let Some(mut data) = read_config(&file, bytes)? else { return Ok(None) };
        let Some(Value::Object(mcp)) = data.get_mut("mcp") else { return Ok(None) };
        let Some(Value::Object(servers)) = mcp.get_mut("servers") else { return Ok(None) };
        let Some(Value::Object(entry)) = servers.get_mut(NAME) else { return Ok(None) };
        let old = entry.get("environment").and_then(Value::as_object).cloned().unwrap_or_default();
        let wanted = environment(&crate::writer::with_jev(&old, jev));
        if entry.get("environment").and_then(Value::as_object) == Some(&wanted) {
            return Ok(None);
        }
        if wanted.is_empty() {
            entry.remove("environment");
        } else {
            entry.insert("environment".into(), Value::Object(wanted));
        }
        Ok(Some(data))
    })
}
