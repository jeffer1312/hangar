//! Serviços de contas e configuração viva usados pelo motor portável.
use super::{
    apply_entries,
    bundle::{Bundle, Error, Fingerprint},
    export::{self, Context, OWNED_SETTINGS},
    files, portable,
};
use hangar_config_bundle::{ErasedFromAccounts, TakenFromAccount, apply::merge, source::Edit};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub type Apply = hangar_config_bundle::apply::Apply<Services>;

/// As preferências do arquivo que o contexto aponta.
fn runtime_of(apply: &Apply) -> Result<super::runtime::RuntimeConfig, Error> {
    let mut runtime = apply
        .services
        .runtime_config
        .clone()
        .map_err(|message| Error::new("config_sync_runtime_invalid", message, json!({})))?;
    runtime.path = apply.context.preferences.clone();
    Ok(runtime)
}

/// Quanto um apagar espera as contas de um arquivo, todas juntas.
const ACCOUNTS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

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
                "comando da barra do Hangar indisponível; a barra desta máquina fica como está"))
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
    fn edit_values(&self, context: &Context, bundle: &Bundle, item: &str, change: Edit) -> Result<(), Error> {
        if item != "engines" {
            return context.owners()?.edit(item, &portable::arriving(bundle), change);
        }
        let mut outcome = Ok(());
        hangar_accounts_service::engines::store::edit(&self.accounts.env, |map| {
            outcome = change(map);
            outcome.is_ok()
        })
        .map_err(|message| Error::new("config_sync_runtime_failed", message, json!({})))?;
        outcome
    }
    fn accept_value(
        &self,
        context: &Context,
        item: &str,
        key: &str,
        value: Value,
        entries: &Map<String, Value>,
        shared: bool,
    ) -> Result<Value, &'static str> {
        if shared && portable::stays(item, key, &value) {
            return Err("config_sync_local_address");
        }
        if item == "engines" {
            // O motor viaja como está gravado: campo que esta versão não conhece fica, e ela o ignora.
            let valid = hangar_accounts_service::accounts::catalog::valid_name(key) && value.is_object();
            return if valid || !shared { Ok(value) } else { Err("config_sync_invalid_entry") };
        }
        let owners = context.owners().map_err(|error| error.code)?;
        owners.accept(item, key, &value, entries)
    }
    fn fingerprint(context: &Context, item: &str, name: &str) -> Result<Option<Fingerprint>, Error> {
        export::members(context, item)?.fingerprint(context, item, name)
    }
    fn apply_preferences(apply: &mut Apply) -> Result<(), Error> {
        use super::runtime_values::{ValueGuard, Values};
        use hangar_core::orq_codec::codec;
        let item = "hangar_prefs";
        let runtime = runtime_of(apply)?;
        if apply.expected.is_some() {
            return apply_entries::preferences(apply, &runtime);
        }
        let incoming = ValueGuard(portable::uncanon_prefs(
            &apply.bundle.items[item]["prefs"],
            &apply.context.roots,
        ));
        let path = runtime.path.clone();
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
        let mut applied = Values(Map::new());
        let mut failed = None;
        for key in pending {
            let changes = Values(
                [(key.clone(), codec::clone_value(&incoming[&key]))]
                    .into_iter()
                    .collect(),
            );
            // Mesmo recusada pode ter sido gravada; a conferência dos vínculos relê o disco.
            applied.insert(key.clone(), codec::clone_value(&incoming[&key]));
            // O `api_key_id` que veio fica: a chave da fila veio com ele.
            match runtime.apply_from_api_keys(&changes, &Default::default()) {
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
                    failed = Some(Error::new(
                        "config_sync_runtime_failed",
                        error.message,
                        json!({}),
                    ));
                    break;
                }
            }
        }
        if let Err(error) = super::entries::note_resets(Path::new(&apply.context.roots.home), &path, &applied, &BTreeSet::new()) {
            tracing::warn!(%error, "main-machine: registro de preferência no padrão não atualizado");
        }
        // Vínculo que ficou para trás faria a próxima troca de chave gravar a antiga por cima do que chegou.
        if let Some(owners) = &apply.context.owners {
            owners.reconcile(&applied)?;
        }
        failed.map_or(Ok(()), Err)
    }
    fn erase_from_accounts(&self, context: &Context, file: &str, gone: &[(Vec<String>, Value)], spared: &BTreeSet<String>) -> ErasedFromAccounts {
        use hangar_accounts_service::accounts::claude_config::{Erased, Wait, erase_from_accounts};
        let settings = Path::new(&context.roots.claude).join("settings.json");
        let principal = if file == "settings.json" { &settings } else { &context.claude_json };
        // Quem chama também roda fora de `spawn_blocking`, e uma conta ocupada segura a trava por segundos.
        let Erased { taken, unread, blocked } = hangar_core::fs::off_runtime(|| {
            erase_from_accounts(&self.accounts.env.home, principal, file, gone, spared, Wait::within(ACCOUNTS_WAIT))
        });
        ErasedFromAccounts { taken, unread, blocked }
    }
    fn give_back_to_accounts(&self, _: &Context, file: &str, taken: &[TakenFromAccount]) {
        use hangar_accounts_service::accounts::claude_config::{Wait, give_back_to_accounts};
        let missed = hangar_core::fs::off_runtime(|| give_back_to_accounts(&self.accounts.env.home, file, taken, Wait::within(ACCOUNTS_WAIT)));
        for account in missed {
            tracing::warn!(%account, "config-sync: a conta ficou sem o valor até a próxima sessão dela, que o copia do principal");
        }
    }
    async fn edit_codex(
        &self,
        context: &Context,
        backups: &Path,
        config: &Value,
        exact: bool,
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
                    let value = if key == "mcp_servers" && (value.is_object() || exact) && current[key].is_object() {
                        let mut merged = current[key].as_object().unwrap().clone();
                        // Os servidores do Hangar são desta máquina, e o pacote nunca os traz.
                        merged.retain(|name, _| !exact || export::MACHINE_MCP.contains(&name.as_str()));
                        merged.extend(value.as_object().into_iter().flatten().map(|(name, server)| (name.clone(), server.clone())));
                        if merged.is_empty() && value.is_null() { Value::Null } else { Value::Object(merged) }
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
