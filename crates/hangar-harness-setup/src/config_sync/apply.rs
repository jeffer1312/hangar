//! Serviços de contas e configuração viva usados pelo motor portável.
use super::{
    bundle::Error,
    export::{self, Context, OWNED_SETTINGS},
    files,
};
use hangar_config_bundle::apply::merge;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub type Apply = hangar_config_bundle::apply::Apply<Services>;
pub use hangar_config_bundle::apply::escapes;

pub struct Services {
    pub accounts: hangar_accounts_service::accounts::AccountService,
    pub runtime_config: Result<super::runtime::RuntimeConfig, String>,
}
impl hangar_config_bundle::Services for Services {
    fn new(context: &Context) -> Self {
        let mut env: BTreeMap<String, String> = [
            ("HOME".into(), context.roots.home.clone()),
            ("USERPROFILE".into(), context.roots.home.clone()),
        ]
        .into();
        if context.claude_json != Path::new(&context.roots.home).join(".claude.json")
            && let Some(dir) = context.claude_json.parent()
        {
            env.insert(
                "CLAUDE_CONFIG_DIR".into(),
                dir.to_string_lossy().into_owned(),
            );
        }
        let accounts = hangar_accounts_service::accounts::AccountService::new(
            hangar_accounts_service::accounts::environment::AccountEnvironment::from_map(env),
        );
        let runtime_config = super::runtime::RuntimeConfig::new(accounts.env.clone());
        Self {
            accounts,
            runtime_config,
        }
    }
    fn valid_account_name(name: &str) -> bool {
        hangar_accounts_service::accounts::catalog::valid_name(name)
    }
    fn status_line_command(&self) -> Option<String> {
        crate::harness_setup::claude_statusline::status_line_command(&self.accounts.env.home)
            .inspect_err(|error| tracing::warn!(code = "config_sync_statusline_command", %error,
                "comando da barra do Hangar indisponível; a forma de antes fica no settings.json"))
            .ok()
    }
    fn is_own_hook(command: &str, own: &BTreeSet<String>) -> bool {
        export::is_own_hook(command, own)
    }
    fn apply_account(apply: &mut Apply, name: &str, entry: &Value) -> Result<(), Error> {
        use hangar_accounts_service::accounts::{Provider, aliases, catalog, claude_config};
        let item = "claude_accounts";
        let path = apply.services.accounts.target(Provider::Claude, name);
        let mut touched = false;
        if !apply
            .services
            .accounts
            .managed(Provider::Claude, &path, name)
        {
            if std::fs::symlink_metadata(&path).is_ok() {
                apply.warn(
                    item,
                    "config_sync_account_not_hangar",
                    json!({"account":name}),
                );
                return Ok(());
            }
            let home = apply.services.accounts.env.home.clone();
            let principal = Some(apply.services.accounts.env.default_claude_json());
            apply
                .services
                .accounts
                .create(Provider::Claude, name, |path| {
                    let result = claude_config::seed(&home, principal.as_deref(), path);
                    claude_config::write_cli_diary(&apply.services.accounts.env, &result.diary);
                    result.result.map(|_| ()).map_err(|error| {
                        catalog::AccountError::new(
                            500,
                            "account_prepare_failed",
                            error.cause(),
                            json!({}),
                        )
                    })
                })
                .map_err(|error| Error::new(error.code, error.message, error.params))?;
            touched = true;
            apply.changed(item, name);
            apply.warn(
                item,
                "config_sync_account_needs_login",
                json!({"account":name}),
            );
        }
        if let Some(alias) = entry["alias"]
            .as_str()
            .map(hangar_core::pycompat::py::strip)
            .filter(|s| !s.is_empty())
        {
            let id = format!("claude:{}", catalog::resolved(&path).display());
            let clean = hangar_core::orq_codec::codec::truncate_string(alias, 40);
            if aliases::read(&apply.services.accounts.env)
                .get(&id)
                .and_then(Value::as_str)
                != Some(clean)
            {
                aliases::set(&apply.services.accounts.env, &id, Some(alias))?;
                touched = true;
            }
        }
        let mut incoming = export::uncanon(&entry["settings"], &apply.context.roots);
        if let Some(map) = incoming.as_object_mut() {
            map.retain(|k, _| {
                !OWNED_SETTINGS.contains(&k.as_str())
                    && !export::ACCOUNT_SKIPPED.contains(&k.as_str())
            });
        }
        if incoming.as_object().is_some_and(|m| !m.is_empty()) {
            let mut changed = Vec::new();
            files::edit_json(&path.join("settings.json"), &apply.backups, |current| {
                changed.clear();
                merge(current, &incoming, "", &mut changed);
                Ok(())
            })?;
            touched |= !changed.is_empty();
        }
        if touched
            && !apply.result(item)["changed"]
                .as_array()
                .unwrap()
                .contains(&json!(name))
        {
            apply.changed(item, name);
        }
        Ok(())
    }
    fn apply_preferences(apply: &mut Apply) -> Result<(), Error> {
        use super::runtime_values::{ValueGuard, Values};
        use hangar_core::orq_codec::codec;
        let item = "hangar_prefs";
        let incoming = ValueGuard(export::uncanon(
            &apply.bundle.items[item]["prefs"],
            &apply.context.roots,
        ));
        let path = apply.context.preferences.clone();
        let mut runtime = apply
            .services
            .runtime_config
            .clone()
            .map_err(|message| Error::new("config_sync_runtime_invalid", message, json!({})))?;
        runtime.path = path.clone();
        let current = Values(runtime.read());
        let pending: Vec<_> = incoming
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| {
                super::preferences::editable(k)
                    && !["sync", "term_origins", "scan_roots"].contains(&k.as_str())
                    && !current
                        .get(*k)
                        .is_some_and(|old| super::value_equality::equal(old, v))
            })
            .map(|(k, _)| k.clone())
            .collect();
        let mut pending = pending;
        pending.sort();
        if !pending.is_empty() && path.exists() {
            std::fs::copy(
                &path,
                files::backup_target(&path, &apply.context.roots, &apply.backups)?,
            )?;
        }
        for key in pending {
            let changes = Values(
                [(key.clone(), codec::clone_value(&incoming[&key]))]
                    .into_iter()
                    .collect(),
            );
            match runtime.apply_checked(&changes, &Default::default()) {
                Ok(value) => {
                    codec::discard(Value::Object(value));
                    apply.changed(item, key);
                }
                Err(error) if error.is_validation() => apply.warn(
                    item,
                    "config_sync_pref_rejected",
                    json!({"key":key,"error":error.message.chars().take(200).collect::<String>()}),
                ),
                Err(error) => {
                    return Err(Error::new(
                        "config_sync_runtime_failed",
                        error.message,
                        json!({}),
                    ));
                }
            }
        }
        Ok(())
    }
    async fn edit_codex(
        &self,
        context: &Context,
        backups: &Path,
        config: &Value,
    ) -> Result<Vec<String>, Error> {
        let mut changed = Vec::new();
        crate::codex_setup::files::edit_config(
            &self.accounts.env,
            &Path::new(&context.roots.codex).join("config.toml"),
            &backups.join("codex"),
            &Path::new(&context.roots.home).join(".hangar/config-sync/work"),
            |current| {
                changed.clear();
                let incoming = config.as_object().ok_or("configuração Codex não é objeto")?;
                let mut edits = Vec::new();
                for (key,value) in incoming {
                    let value = if key == "mcp_servers" && value.is_object() && current[key].is_object() {
                        let mut merged = current[key].as_object().unwrap().clone();
                        merged.extend(value.as_object().unwrap().clone());
                        Value::Object(merged)
                    } else { value.clone() };
                    if current.get(key).unwrap_or(&Value::Null) != &value {
                        changed.push(format!("config:{key}"));
                        edits.push(json!({"keyPath":hangar_core::pycompat::pyjson::dumps(&json!(key),false),"value":value,"mergeStrategy":"replace"}));
                    }
                }
                Ok(edits)
            },
        ).await.map_err(|error|Error::new("config_sync_codex_failed",error,json!({})))?;
        Ok(changed)
    }
}
