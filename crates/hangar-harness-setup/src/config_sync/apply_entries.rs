//! As preferências no caminho sozinho: cada entrada é conferida e gravada sob as travas dela, e diz o que aconteceu.
use std::{collections::BTreeSet, path::Path};

use hangar_main_machine::update_state;
use serde_json::{Map, Value, json};

use super::{
    apply::Apply,
    bundle::{Error, Outcome, hash},
    entries, export, files,
    portable::{self, Portable, Service},
    runtime::RuntimeConfig,
    runtime_error::RuntimeError,
};

const ITEM: &str = "hangar_prefs";
const REJECTED: &str = "config_sync_pref_rejected";
const UNKNOWN: &str = "config_sync_pref_unknown";
/// Com o que é só daqui na frente, o serviço que veio nunca seria usado.
const LOCAL_ONLY: &str = "config_sync_local_only";

/// O que fazer com uma preferência solta.
enum Change {
    Set(Value),
    /// De volta ao padrão: é um valor, e o registro dele fica.
    Reset,
    Remove,
}

pub(super) fn preferences(apply: &mut Apply, runtime: &RuntimeConfig) -> Result<(), Error> {
    let data = apply.bundle.items[ITEM].clone();
    let removed = apply.bundle.removed.get(ITEM).cloned().unwrap_or_default();
    for (key, value) in data["prefs"].as_object().into_iter().flatten() {
        plain(apply, runtime, key, Change::Set(value.clone()))?;
    }
    for key in data["resets"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        plain(apply, runtime, key, Change::Reset)?;
    }
    for (name, value) in data["services"].as_object().into_iter().flatten() {
        match portable::service(name) {
            Some(found) => service(apply, runtime, found, Some(value))?,
            None => apply.settle(&entries::service_entry(name), Outcome::refused(UNKNOWN)),
        }
    }
    // `worktrees` e `placement` são arquivos próprios, de quem chamou.
    for key in removed.iter().filter(|key| !["worktrees", "placement"].contains(&key.as_str())) {
        match entries::service_of(key) {
            Some(found) => service(apply, runtime, found, None)?,
            None => plain(apply, runtime, key, Change::Remove)?,
        }
    }
    Ok(())
}

/// O arquivo de antes, uma vez por aplicação.
fn backup(apply: &Apply, path: &Path) -> Result<(), Error> {
    let target = files::backup_target(path, &apply.context.roots, &apply.backups)?;
    if path.exists() && !target.exists() {
        std::fs::copy(path, target)?;
    }
    Ok(())
}

/// A gravação pode falhar depois do arquivo salvo (o Computer Use lê o Jev de outro lugar): vale o que ficou no disco.
fn written(
    runtime: &RuntimeConfig,
    result: Result<Option<Map<String, Value>>, RuntimeError>,
    changed: impl Fn(&Map<String, Value>) -> bool,
) -> (Option<Map<String, Value>>, Option<RuntimeError>) {
    match result {
        Ok(now) => (now, None),
        Err(error) => (runtime.read_strict().ok().filter(changed), Some(error)),
    }
}

fn runtime_failed(error: RuntimeError) -> Error {
    Error::new("config_sync_runtime_failed", error.message, json!({}))
}

fn plain(apply: &mut Apply, runtime: &RuntimeConfig, key: &str, change: Change) -> Result<(), Error> {
    let entry = format!("{ITEM}/{key}");
    if !portable::plain_pref(key) {
        apply.settle(&entry, Outcome::refused(UNKNOWN));
        return Ok(());
    }
    let roots = apply.context.roots.clone();
    let was_reset = entries::resets(&apply.context)?.contains(&entry);
    let of = |values: &Map<String, Value>| match values.get(key) {
        Some(value) => Some(hash(&portable::canon_pref(key, value, &roots))),
        None => was_reset.then(portable::reset_hash),
    };
    let incoming = match &change {
        Change::Set(value) => Some(portable::uncanon_pref(key, value, &roots)),
        Change::Reset | Change::Remove => None,
    };
    let mut before = None;
    let mut refused = None;
    let mut failed = None;
    let this: &Apply = apply;
    let result = runtime.apply_with(|current| {
        before = of(current);
        refused = this.verdict(&entry, &[before.as_deref()]);
        if refused.is_some() || current.get(key) == incoming.as_ref() {
            return None;
        }
        failed = backup(this, &runtime.path).err();
        if failed.is_some() {
            return None;
        }
        Some(match &incoming {
            Some(value) => ([(key.to_owned(), value.clone())].into_iter().collect(), BTreeSet::new()),
            None => (Map::new(), [key.to_owned()].into()),
        })
    });
    if let Some(error) = failed {
        return Err(error);
    }
    let (now, error) = written(runtime, result, |now| of(now) != before);
    if let Some(refused) = refused {
        apply.settle(&entry, refused);
        return Ok(());
    }
    if let Some(error) = error {
        apply.warn(ITEM, REJECTED, json!({"key":key,"error":error.message.chars().take(200).collect::<String>()}));
        if now.is_none() {
            if !error.is_validation() {
                return Err(runtime_failed(error));
            }
            apply.settle(&entry, Outcome::refused(REJECTED));
            return Ok(());
        }
    }
    if now.is_some() {
        apply.changed(ITEM, key);
    }
    let (stored, received) = match &change {
        Change::Set(value) => (now.as_ref().map_or_else(|| before.clone(), &of), Some(hash(value))),
        Change::Reset => (Some(portable::reset_hash()), Some(portable::reset_hash())),
        Change::Remove => (None, None),
    };
    let reset = matches!(change, Change::Reset);
    if reset != was_reset {
        update_state(Path::new(&roots.home), |state| {
            if reset { state.resets.insert(entry.clone()) } else { state.resets.remove(&entry) }
        })?;
    }
    let replaced = before.is_some() && before != stored;
    apply.settle(&entry, Outcome::Applied { stored, received, replaced });
    Ok(())
}

/// Endereço, chave, modelo e vínculo entram juntos. O vínculo é do cadastro de chaves, cuja trava vem antes da das
/// preferências. `value` ausente apaga o serviço.
fn service(apply: &mut Apply, runtime: &RuntimeConfig, service: &'static Service, value: Option<&Value>) -> Result<(), Error> {
    let entry = entries::service_entry(service.name);
    let roots = apply.context.roots.clone();
    let incoming = value.map(|value| export::uncanon(value, &roots));
    if let Some(incoming) = &incoming {
        let fields = incoming["fields"].as_object();
        let code = if fields.is_none_or(|fields| fields.keys().any(|field| !service.fields.contains(&field.as_str()))) {
            Some(UNKNOWN)
        } else if fields.is_some_and(|fields| portable::portable(service, fields, None, &roots) == Portable::Stays) {
            Some("config_sync_local_address")
        } else {
            None
        };
        if let Some(code) = code {
            apply.settle(&entry, Outcome::refused(code));
            return Ok(());
        }
    }
    let empty = Map::new();
    let fields = incoming.as_ref().and_then(|value| value["fields"].as_object()).unwrap_or(&empty);
    let binding_key = service.feature.map(|feature| format!("{}{feature}", entries::BINDING));

    let mut outcome = None;
    let mut warning = None;
    let mut saved = false;
    let this: &Apply = apply;
    let mut change = |keys: &mut Map<String, Value>| -> Result<(), Error> {
        let mut before = None;
        let mut failed = None;
        let mut next = keys.clone();
        if let Some(binding_key) = &binding_key {
            next.shift_remove(binding_key);
            // Só vale vínculo com uma chave que está aqui e é a que o serviço usa: a próxima troca dela o regrava.
            if let Some(id) = incoming.as_ref().and_then(|value| value["binding"].as_str())
                && portable::uses_key(fields, keys, id)
            {
                next.insert(binding_key.clone(), json!(id));
            }
        }
        let of = |values: &Map<String, Value>, keys: &Map<String, Value>| {
            portable::portable(service, values, entries::binding_of(service, keys), &roots)
        };
        let result = runtime.apply_with(|current| {
            let here = of(current, keys);
            before = here.hash();
            // Desfazer devolve o serviço ao lado do que é só daqui.
            outcome = if here == Portable::Stays && !this.bundle.restoring {
                Some(Outcome::Stale)
            } else {
                this.verdict(&entry, &[before.as_deref()])
            };
            if outcome.is_some() || before == value.map(hash) {
                return None;
            }
            let (changes, remove) = portable::overlay(service, current, fields, entries::binding_of(service, &next));
            let mut after = current.clone();
            after.retain(|field, _| !remove.contains(field));
            after.extend(changes.clone());
            if value.is_some() && of(&after, &next) == Portable::Stays {
                outcome = Some(Outcome::refused(LOCAL_ONLY));
                return None;
            }
            failed = std::iter::once(runtime.path.clone())
                .chain(this.context.value_files("api_keys"))
                .try_for_each(|path| backup(this, &path))
                .err();
            if failed.is_some() {
                return None;
            }
            Some((changes, remove))
        });
        if let Some(error) = failed {
            return Err(error);
        }
        let (now, error) = written(runtime, result, |now| of(now, keys).hash() != before);
        if outcome.is_some() {
            return Ok(());
        }
        if let Some(error) = error {
            warning = Some(error.message.chars().take(200).collect::<String>());
            if now.is_none() {
                if !error.is_validation() {
                    return Err(runtime_failed(error));
                }
                outcome = Some(Outcome::refused(REJECTED));
                return Ok(());
            }
        }
        let stored = match &now {
            Some(now) => {
                saved = true;
                let stored = of(now, &next).hash();
                *keys = next;
                stored
            }
            None => before.clone(),
        };
        let replaced = before.is_some() && before != stored;
        outcome = Some(Outcome::Applied { stored, received: value.map(hash), replaced });
        Ok(())
    };
    match &this.context.owners {
        Some(owners) => owners.edit("api_keys", &BTreeSet::new(), &mut change)?,
        // Fora do servidor não há cadastro.
        None => change(&mut Map::new())?,
    }
    if let Some(warning) = warning {
        apply.warn(ITEM, REJECTED, json!({"key":service.name,"error":warning}));
    }
    if saved {
        apply.changed(ITEM, format!("service:{}", service.name));
    }
    apply.settle(&entry, outcome.unwrap_or(Outcome::Stale));
    Ok(())
}
