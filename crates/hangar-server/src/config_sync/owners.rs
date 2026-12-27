//! O cadastro de chaves e os ajustes de sessão para a configuração compartilhada: a leitura e a gravação são dos donos deles.
use std::{collections::BTreeSet, sync::Arc};

use hangar_runtime::session_defaults::transfer as settings;
use serde_json::{Map, Value, json};

use super::{
    bundle::Error,
    source::{Edit, Owners},
};
use crate::{
    api_keys::{self, Feature, transfer as keys},
    routes::AppState,
};

#[cfg(test)]
#[path = "owners_tests.rs"]
mod tests;

pub(super) struct ServerOwners(pub Arc<AppState>);

fn failed(error: impl std::fmt::Display) -> Error {
    Error::new("config_sync_unreadable", error.to_string(), json!({}))
}
fn unknown(item: &str) -> Error {
    Error::new("config_sync_unknown_item", format!("item desconhecido: {item}"), json!({"items":item}))
}

impl Owners for ServerOwners {
    fn read(&self, item: &str) -> Result<Map<String, Value>, Error> {
        match item {
            "api_keys" => keys::entries(&self.0.memory_state()).map_err(failed),
            "hangar_settings" => settings::read(&self.0.accounts.env.home).map_err(failed),
            _ => Err(unknown(item)),
        }
    }
    fn edit(&self, item: &str, arriving: &BTreeSet<&str>, change: Edit) -> Result<(), Error> {
        let mut outcome = Ok(());
        let run = |entries: &mut Map<String, Value>| {
            outcome = change(entries);
            outcome.is_ok()
        };
        match item {
            "api_keys" => {
                let arriving = arriving.iter().filter_map(|feature| Feature::parse(feature)).collect();
                keys::edit(&self.0.memory_state(), &arriving, run).map_err(failed)?;
            }
            "hangar_settings" => {
                settings::edit(&self.0.accounts.env.home, run).map_err(failed)?;
                self.0.list.invalidate();
            }
            _ => return Err(unknown(item)),
        }
        outcome
    }
    fn accept(&self, item: &str, key: &str, value: &Value, entries: &Map<String, Value>) -> Result<Value, &'static str> {
        match item {
            "api_keys" => keys::accept(key, value, entries),
            "hangar_settings" => settings::accept(key, value),
            _ => Err("config_sync_unknown_item"),
        }
    }
    fn known_settings(&self) -> Vec<String> {
        settings::known().map(str::to_owned).to_vec()
    }
    fn adopt_key_ids(&self, incoming: &Map<String, Value>) -> Result<(), Error> {
        keys::adopt_ids(&self.0.memory_state(), incoming).map_err(failed)
    }
    fn reconcile(&self, changes: &Map<String, Value>) -> Result<(), Error> {
        api_keys::reconcile_runtime_changes(&self.0.memory_state(), changes, &BTreeSet::new()).map_err(failed)
    }
}
