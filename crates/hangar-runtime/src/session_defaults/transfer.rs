//! Os ajustes da sessão como `chave → valor` para a configuração compartilhada: `defaults:<escopo>`, `options:<campo>` e
//! `auto_hide:<campo>`. Os três arquivos recusam campo desconhecido, e um que não abre impede criar sessão: só entra o que
//! os tipos daqui leem.
use std::{collections::BTreeMap, io, path::Path};

use hangar_session_open_policy::{Defaults, SessionOptions};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::store;
use crate::session_visibility::config::{self, AutoHide, Sleep, in_range};

const DEFAULTS: &str = "defaults:";
const OPTIONS: &str = "options:";
const AUTO_HIDE: &str = "auto_hide:";
const UNKNOWN: &str = "config_sync_pref_unknown";
const REJECTED: &str = "config_sync_pref_rejected";

fn fields(prefix: &str, value: &impl Serialize) -> io::Result<Map<String, Value>> {
    let Value::Object(fields) = serde_json::to_value(value)? else { return Err(io::Error::other("ajuste sem campos")) };
    Ok(fields.into_iter().map(|(field, value)| (format!("{prefix}{field}"), value)).collect())
}

/// As opções e a ocultação que esta versão conhece. O padrão da abertura tem escopo livre.
pub fn known() -> io::Result<Vec<String>> {
    let mut known = fields(OPTIONS, &SessionOptions::default())?;
    known.append(&mut fields(AUTO_HIDE, &AutoHide::default())?);
    Ok(known.keys().cloned().collect())
}

/// O que está gravado; arquivo ausente não traz entrada, e ilegível é erro.
pub fn read(home: &Path) -> io::Result<Map<String, Value>> {
    let mut entries = Map::new();
    for (scope, value) in store::read(&store::path(home))? {
        entries.insert(format!("{DEFAULTS}{scope}"), serde_json::to_value(value)?);
    }
    if let Some(options) = store::options(home)? {
        entries.append(&mut fields(OPTIONS, &options)?);
    }
    if let Some(value) = store::read_json::<AutoHide>(&config::path(home))? {
        entries.append(&mut fields(AUTO_HIDE, &value)?);
    }
    Ok(entries)
}

/// O valor como esta versão o guarda, ou o código da recusa.
pub fn accept(key: &str, value: &Value) -> Result<Value, &'static str> {
    if let Some(scope) = key.strip_prefix(DEFAULTS) {
        let provider = serde_json::from_str::<(String, String, String)>(scope)
            .ok()
            .filter(|(provider, engine, account)| store::scope_key(provider, engine, account).as_deref() == Some(scope))
            .ok_or(UNKNOWN)?
            .0;
        let defaults: Option<Defaults> = serde_json::from_value(value.clone()).map_err(|_| UNKNOWN)?;
        return match &defaults {
            Some(defaults) if !store::accepts(&provider, defaults) => Err(REJECTED),
            _ => Ok(json!(defaults)),
        };
    }
    let valid = match key {
        "options:conversation_beta" | "options:code_mode" | "auto_hide:enabled" => value.is_boolean(),
        "auto_hide:after_minutes" => value.as_u64().and_then(|n| u32::try_from(n).ok()).is_some_and(in_range),
        "auto_hide:sleep" => {
            let sleep = serde_json::from_value::<Sleep>(value.clone()).map_err(|_| UNKNOWN)?;
            in_range(sleep.after_minutes)
        }
        _ => return Err(UNKNOWN),
    };
    if valid { Ok(value.clone()) } else { Err(REJECTED) }
}

/// Os campos de `prefix` sobre o padrão; sem nenhum, o arquivo sai.
fn save_fields<T: Default + Serialize + DeserializeOwned>(path: &Path, prefix: &str, entries: &Map<String, Value>) -> io::Result<()> {
    let mut value = serde_json::to_value(T::default())?;
    let mut empty = true;
    for (field, chosen) in entries.iter().filter_map(|(key, value)| Some((key.strip_prefix(prefix)?, value))) {
        value[field] = chosen.clone();
        empty = false;
    }
    if empty {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    store::save(path, &serde_json::from_value::<T>(value)?)
}

/// Lê, muda e grava sob as travas das rotas de cada arquivo, sempre na mesma ordem; `false` não grava.
pub fn edit(home: &Path, change: impl FnOnce(&mut Map<String, Value>) -> bool) -> io::Result<()> {
    let (defaults, options, auto_hide) = (store::path(home), store::options_path(home), config::path(home));
    let _locks = [store::lock(&defaults)?, store::lock(&options)?, store::lock(&auto_hide)?];
    let before = read(home)?;
    let mut next = before.clone();
    if !change(&mut next) {
        return Ok(());
    }
    let changed = |prefix: &str| {
        let part = |entries: &Map<String, Value>| -> BTreeMap<String, Value> {
            entries.iter().filter(|(key, _)| key.starts_with(prefix)).map(|(key, value)| (key.clone(), value.clone())).collect()
        };
        part(&before) != part(&next)
    };
    if changed(DEFAULTS) {
        let mut scopes: BTreeMap<&str, Option<Defaults>> = BTreeMap::new();
        for (scope, value) in next.iter().filter_map(|(key, value)| Some((key.strip_prefix(DEFAULTS)?, value))) {
            scopes.insert(scope, serde_json::from_value(value.clone())?);
        }
        store::save(&defaults, &scopes)?;
    }
    if changed(OPTIONS) {
        save_fields::<SessionOptions>(&options, OPTIONS, &next)?;
    }
    if changed(AUTO_HIDE) {
        save_fields::<AutoHide>(&auto_hide, AUTO_HIDE, &next)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_of_a_newer_version_is_refused_and_the_files_still_open() {
        let home = tempfile::tempdir().unwrap();
        let claude = format!("{DEFAULTS}{}", store::scope_key("claude", "", "").unwrap());
        assert!(read(home.path()).unwrap().is_empty(), "sem arquivo não há entrada");
        let chosen = json!({"model": "opus", "effort": "high", "permission": "plan"});
        let mut newer = chosen.clone();
        newer["turbo"] = json!(true);
        assert_eq!(accept(&claude, &chosen), Ok(chosen.clone()));
        assert_eq!(accept(&claude, &Value::Null), Ok(Value::Null));
        for (key, value, code) in [
            (claude.as_str(), newer, UNKNOWN),
            (claude.as_str(), json!({"model": "opus", "effort": "altíssimo", "permission": ""}), REJECTED),
            ("defaults:[\"agente-novo\",\"\",\"\"]", Value::Null, UNKNOWN),
            ("options:opcao_nova", json!(true), UNKNOWN),
            ("options:code_mode", json!("sim"), REJECTED),
            ("auto_hide:after_minutes", json!(0), REJECTED),
            ("auto_hide:sleep", json!({"enabled": true, "after_minutes": 60, "extra": 1}), UNKNOWN),
        ] {
            assert_eq!(accept(key, &value), Err(code), "{key}");
        }
        edit(home.path(), |entries| {
            entries.insert(claude.clone(), chosen.clone());
            entries.insert("options:code_mode".into(), json!(true));
            entries.insert("auto_hide:after_minutes".into(), json!(60));
            true
        })
        .unwrap();
        assert_eq!(store::saved(home.path(), "claude", "", "").unwrap().unwrap().model, "opus");
        assert_eq!(store::options(home.path()).unwrap().unwrap(), SessionOptions { conversation_beta: false, code_mode: true });
        assert_eq!(config::load(home.path()).unwrap(), AutoHide { after_minutes: 60, ..Default::default() });
        edit(home.path(), |entries| {
            entries.retain(|key, _| !key.starts_with(OPTIONS));
            true
        })
        .unwrap();
        assert_eq!(store::options(home.path()).unwrap(), None);
        std::fs::write(config::path(home.path()), "{").unwrap();
        assert!(edit(home.path(), |_| true).is_err());
    }
}
