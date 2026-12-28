//! A entrada `hangar-computer-control` no `opencode.json(c)` global, ao lado das entradas do Claude.
//! O `mcp-register` cria a pasta e o arquivo com o MCP do Hangar; aqui só se toca no arquivo quando ele
//! já existe (ou a pasta existe), e um arquivo com comentários JSONC é preservado: a alteração é
//! recusada com a entrada pronta a colar à mão.
use std::path::{Path, PathBuf};

use hangar_core::warn_cause::WarnCause;
use hangar_opencode::config::{ConfigSupport, config_support, version_text};
use serde_json::{Map, Value, json};

use crate::writer::update_utf8;
use crate::{Error, NAME, Paths};

/// Chaves que o Hangar liga e desliga neste ambiente; as outras que a pessoa pôs na entrada ficam.
const MANAGED_ENV: [&str; 9] = [
    "HCC_AGENT_CONFIG", "HCC_AGENTS_DIR", "TYPESAFE_API_KEY", "JEV_ENDPOINT", "JEV_MODEL",
    "LLM_PROXY_URL", "LLM_MODEL", "LLM_EFFORT", "LLM_PROXY_KEY",
];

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

fn read_config(path: &Path, bytes: Option<&[u8]>) -> Result<(Map<String, Value>, bool), Error> {
    let Some(bytes) = bytes else { return Ok((Map::new(), false)) };
    let text = std::str::from_utf8(bytes).map_err(|_| invalid(path, "o arquivo não é texto UTF-8"))?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok((Map::new(), false));
    }
    let comments = hangar_core::jsonc::has_comments(text);
    match hangar_core::jsonc::parse(text) {
        Some(Value::Object(data)) => {
            checked_shape(&data, path)?;
            Ok((data, comments))
        }
        _ => Err(invalid(path, "JSONC inválido")),
    }
}

fn checked_shape(data: &Map<String, Value>, path: &Path) -> Result<(), Error> {
    let Some(mcp) = data.get("mcp") else { return Ok(()) };
    let Value::Object(mcp) = mcp else { return Err(invalid(path, "mcp não é um objeto")) };
    let Some(servers) = mcp.get("servers") else { return Ok(()) };
    if !servers.is_object() {
        return Err(invalid(path, "mcp.servers não é um objeto"));
    }
    Ok(())
}

fn invalid(path: &Path, detail: &str) -> Error {
    Error::read(path, "json_invalid", format!("{}: {detail}", path.display()), WarnCause::new("json_invalid"))
}

fn version_error(path: &Path, version: Option<[u64; 3]>) -> Error {
    let detail = match version {
        Some(version) => format!(
            "OpenCode {} é antigo e não aceita mcp.servers; atualize o OpenCode para o Hangar registrar o Computer Use",
            version_text(version)
        ),
        None => "não deu para ler a versão do OpenCode instalado; mcp.servers não foi gravado".to_owned(),
    };
    Error {
        status: 409,
        code: "erro_computer_control_opencode_version",
        msg: format!("{}: {detail}", path.display()),
        params: json!({"file": path.to_string_lossy()}),
        cause: Some(WarnCause::new("other")),
    }
}

/// O OpenCode antigo não aceita `mcp.servers` e recusaria o arquivo inteiro; não grava nele.
fn check_support(paths: &Paths, path: &Path) -> Result<(), Error> {
    let env = paths.opencode_env.clone().unwrap_or_else(|| std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect());
    match config_support(&env, Some(&paths.home)) {
        ConfigSupport::Supported => Ok(()),
        ConfigSupport::TooOld(version) => Err(version_error(path, Some(version))),
        ConfigSupport::Unknown => Err(version_error(path, None)),
    }
}

/// Chaves sem segredo que o trecho deixa prontas; todo o resto vira `***` para não vazar chave nem
/// variável da pessoa no diário, e a mensagem manda trocar.
const PRINTABLE_ENV: [&str; 5] = ["HCC_AGENT_CONFIG", "HCC_AGENTS_DIR", "JEV_MODEL", "LLM_MODEL", "LLM_EFFORT"];

fn comments_error(path: &Path, entry: Option<&Map<String, Value>>) -> Error {
    let mut message = format!(
        "{} tem comentários JSONC; não regravo para não apagá-los — edite `mcp.servers` à mão",
        path.display()
    );
    if let Some(entry) = entry {
        let mut safe = entry.clone();
        let mut masked = false;
        if let Some(Value::Object(environment)) = safe.get_mut("environment") {
            for (key, value) in environment.iter_mut() {
                if !PRINTABLE_ENV.contains(&key.as_str()) {
                    *value = json!("***");
                    masked = true;
                }
            }
        }
        if let Ok(entry) = serde_json::to_string(&Value::Object(safe)) {
            message.push_str(&format!(" e acrescente `\"{NAME}\": {entry}`"));
        }
        if masked {
            message.push_str(" (troque os `***` pelos valores reais)");
        }
    }
    Error {
        status: 409,
        code: "erro_computer_control_opencode_comments",
        msg: message,
        params: json!({"file": path.to_string_lossy()}),
        cause: Some(WarnCause::new("other")),
    }
}

fn environment(env: &Map<String, Value>) -> Map<String, Value> {
    env.iter()
        .filter(|(_, value)| value.as_str().is_some_and(|text| !text.is_empty()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

enum Change<'a> {
    Set { command: &'a str, env: &'a Map<String, Value> },
    Remove,
    SyncJev(&'a Map<String, Value>),
}

fn current_servers(data: &Map<String, Value>) -> Option<&Map<String, Value>> {
    data.get("mcp").and_then(Value::as_object).and_then(|mcp| mcp.get("servers")).and_then(Value::as_object)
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

fn apply_change(paths: &Paths, data: &mut Map<String, Value>, comments: bool, path: &Path, change: Change<'_>) -> Result<bool, Error> {
    match change {
        Change::Set { command, env } => {
            let current = current_servers(data).and_then(|servers| servers.get(NAME));
            let old = current.and_then(Value::as_object);
            let mut merged = old.and_then(|entry| entry.get("environment")).and_then(Value::as_object)
                .map(environment).unwrap_or_default();
            for key in MANAGED_ENV {
                merged.remove(key);
            }
            for (key, value) in environment(env) {
                merged.insert(key, value);
            }
            let mut wanted = old.cloned().unwrap_or_default();
            for key in ["url", "headers", "oauth"] {
                wanted.remove(key);
            }
            wanted.insert("type".into(), json!("local"));
            wanted.insert("command".into(), json!([command]));
            if merged.is_empty() {
                wanted.remove("environment");
            } else {
                wanted.insert("environment".into(), Value::Object(merged));
            }
            if current == Some(&Value::Object(wanted.clone())) {
                return Ok(false);
            }
            check_support(paths, path)?;
            if comments {
                return Err(comments_error(path, Some(&wanted)));
            }
            let servers = servers_mut(data, path)?;
            servers.insert(NAME.into(), Value::Object(wanted));
            Ok(true)
        }
        Change::Remove => {
            let current = current_servers(data).and_then(|servers| servers.get(NAME));
            if current.is_none() {
                return Ok(false);
            }
            if comments {
                return Err(comments_error(path, None));
            }
            let servers = servers_mut(data, path)?;
            servers.shift_remove(NAME);
            Ok(true)
        }
        Change::SyncJev(jev) => {
            let Some(Value::Object(entry)) = current_servers(data).and_then(|servers| servers.get(NAME)) else {
                return Ok(false);
            };
            let old = entry.get("environment").and_then(Value::as_object).map(environment).unwrap_or_default();
            let wanted = environment(&crate::writer::with_jev(&old, jev));
            if old == wanted {
                return Ok(false);
            }
            check_support(paths, path)?;
            if comments {
                return Err(comments_error(path, None));
            }
            let servers = servers_mut(data, path)?;
            let Some(Value::Object(entry)) = servers.get_mut(NAME) else { return Ok(false) };
            if wanted.is_empty() {
                entry.remove("environment");
            } else {
                entry.insert("environment".into(), Value::Object(wanted));
            }
            Ok(true)
        }
    }
}

/// Grava (ou atualiza) a entrada local com o comando e o ambiente dados, preservando as opções e as
/// variáveis que a pessoa pôs no servidor. `Ok(false)` quando nada mudou.
pub(crate) fn set(paths: &Paths, command: &str, env: &Map<String, Value>) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    update_utf8(&file, true, |bytes| {
        let (mut data, comments) = read_config(&file, bytes)?;
        Ok(apply_change(paths, &mut data, comments, &file, Change::Set { command, env })?.then_some(data))
    })
}

pub(crate) fn remove(paths: &Paths) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    update_utf8(&file, false, |bytes| {
        let (mut data, comments) = read_config(&file, bytes)?;
        Ok(apply_change(paths, &mut data, comments, &file, Change::Remove)?.then_some(data))
    })
}

/// Leva o env do Jev à entrada existente, sem criá-la. `Ok(false)` quando nada mudou.
pub(crate) fn sync_jev(paths: &Paths, jev: &Map<String, Value>) -> Result<bool, Error> {
    let Some(file) = file(paths) else { return Ok(false) };
    update_utf8(&file, true, |bytes| {
        let (mut data, comments) = read_config(&file, bytes)?;
        Ok(apply_change(paths, &mut data, comments, &file, Change::SyncJev(jev))?.then_some(data))
    })
}

/// A entrada atual do Computer Use no OpenCode, se houver; lê o JSONC mesmo com comentários.
pub(crate) fn existing(paths: &Paths) -> Result<Option<Value>, Error> {
    let Some(file) = file(paths) else { return Ok(None) };
    let raw = crate::files::read_raw(&file)?;
    let (data, _) = read_config(&file, raw.as_deref())?;
    Ok(current_servers(&data).and_then(|servers| servers.get(NAME)).cloned())
}

pub(crate) fn uses_package(entry: &Value, command: &str) -> bool {
    entry.get("command").and_then(Value::as_array).and_then(|command| command.first()).and_then(Value::as_str)
        == Some(command)
}
