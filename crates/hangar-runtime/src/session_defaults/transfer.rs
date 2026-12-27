//! Os ajustes da sessão como `chave → valor` para a configuração compartilhada: `defaults:<escopo>`, `options` e
//! `auto_hide`. Os dois últimos vão inteiros: com um campo só, o padrão dos outros passaria por escolha da pessoa. Os três
//! arquivos recusam campo desconhecido, e um que não abre impede criar sessão: só entra o que os tipos daqui leem.
use std::{collections::BTreeMap, io, path::Path};

use hangar_session_open_policy::{Defaults, SessionOptions};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::store;
use crate::session_visibility::config::{self, AutoHide, in_range};

const DEFAULTS: &str = "defaults:";
const OPTIONS: &str = "options";
const AUTO_HIDE: &str = "auto_hide";
const UNKNOWN: &str = "config_sync_pref_unknown";
const REJECTED: &str = "config_sync_pref_rejected";

/// As entradas de nome fixo. O padrão da abertura tem escopo livre.
pub fn known() -> [&'static str; 2] {
    [OPTIONS, AUTO_HIDE]
}

/// O que está gravado; arquivo ausente não traz entrada, e ilegível é erro.
pub fn read(home: &Path) -> io::Result<Map<String, Value>> {
    let mut entries = Map::new();
    for (scope, value) in store::read(&store::path(home))? {
        entries.insert(format!("{DEFAULTS}{scope}"), serde_json::to_value(value)?);
    }
    if let Some(options) = store::options(home)? {
        entries.insert(OPTIONS.to_owned(), serde_json::to_value(options)?);
    }
    if let Some(value) = store::read_json::<AutoHide>(&config::path(home))? {
        entries.insert(AUTO_HIDE.to_owned(), serde_json::to_value(value)?);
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
    match key {
        OPTIONS => serde_json::from_value::<SessionOptions>(value.clone()).map(|options| json!(options)).map_err(|_| UNKNOWN),
        AUTO_HIDE => {
            let chosen: AutoHide = serde_json::from_value(value.clone()).map_err(|_| UNKNOWN)?;
            if in_range(chosen.after_minutes) && in_range(chosen.sleep.after_minutes) { Ok(json!(chosen)) } else { Err(REJECTED) }
        }
        _ => Err(UNKNOWN),
    }
}

/// Sem valor, o arquivo sai.
fn save_whole<T: Serialize + DeserializeOwned>(path: &Path, value: Option<&Value>) -> io::Result<()> {
    match value {
        Some(value) => store::save(path, &serde_json::from_value::<T>(value.clone())?),
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
    }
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
    let scoped = |entries: &Map<String, Value>| -> BTreeMap<String, Value> {
        entries.iter().filter(|(key, _)| key.starts_with(DEFAULTS)).map(|(key, value)| (key.clone(), value.clone())).collect()
    };
    if scoped(&before) != scoped(&next) {
        let mut scopes: BTreeMap<&str, Option<Defaults>> = BTreeMap::new();
        for (scope, value) in next.iter().filter_map(|(key, value)| Some((key.strip_prefix(DEFAULTS)?, value))) {
            scopes.insert(scope, serde_json::from_value(value.clone())?);
        }
        store::save(&defaults, &scopes)?;
    }
    if before.get(OPTIONS) != next.get(OPTIONS) {
        save_whole::<SessionOptions>(&options, next.get(OPTIONS))?;
    }
    if before.get(AUTO_HIDE) != next.get(AUTO_HIDE) {
        save_whole::<AutoHide>(&auto_hide, next.get(AUTO_HIDE))?;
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
            ("nova", json!(true), UNKNOWN),
            (OPTIONS, json!({"conversation_beta": false, "code_mode": true, "opcao_nova": true}), UNKNOWN),
            (AUTO_HIDE, json!({"enabled": true, "after_minutes": 0}), REJECTED),
            (AUTO_HIDE, json!({"enabled": true, "after_minutes": 60, "sleep": {"enabled": true, "after_minutes": 60, "extra": 1}}), UNKNOWN),
        ] {
            assert_eq!(accept(key, &value), Err(code), "{key}");
        }
        edit(home.path(), |entries| {
            entries.insert(claude.clone(), chosen.clone());
            entries.insert(OPTIONS.into(), json!({"conversation_beta": false, "code_mode": true}));
            entries.insert(AUTO_HIDE.into(), json!({"enabled": true, "after_minutes": 60}));
            true
        })
        .unwrap();
        assert_eq!(store::saved(home.path(), "claude", "", "").unwrap().unwrap().model, "opus");
        assert_eq!(store::options(home.path()).unwrap().unwrap(), SessionOptions { conversation_beta: false, code_mode: true });
        assert_eq!(config::load(home.path()).unwrap(), AutoHide { enabled: true, after_minutes: 60, ..Default::default() });
        edit(home.path(), |entries| entries.shift_remove(OPTIONS).is_some()).unwrap();
        assert_eq!(store::options(home.path()).unwrap(), None);
        std::fs::write(config::path(home.path()), "{").unwrap();
        assert!(edit(home.path(), |_| true).is_err());
    }
}
