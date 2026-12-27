//! Instalação pelo CLI do destino, preservando os registros e avisos de cada plugin.
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::Path,
};

use serde_json::{Value, json};

use hangar_core::pycompat::truthy;

use crate::{
    Services,
    apply::Apply,
    bundle::{Error, Outcome, reason},
    files, source as export,
};

impl<S: Services> Apply<S> {
    pub async fn apply_codex_config(&mut self) -> Result<(), Error> {
        let item = "codex";
        let mut config = export::uncanon(&self.bundle.items[item]["config"], &self.context.roots);
        if !truthy(&config) || !self.programs.contains_key("codex") {
            return Ok(());
        }
        if let Some(servers) = config["mcp_servers"].as_object_mut() {
            for (name, server) in servers {
                if server.is_object() {
                    self.fix_commands(item, server, name);
                }
            }
        }
        let changed = self
            .services
            .edit_codex(&self.context, &self.backups, &config)
            .await?;
        for key in changed {
            self.changed(item, key);
        }
        Ok(())
    }

    pub async fn install_plugins_with<F, Fut>(&mut self, mut run: F) -> Result<(), Error>
    where
        F: FnMut(Vec<String>) -> Fut,
        Fut: Future<Output = (bool, String)>,
    {
        let item = "claude_plugins";
        // Entrada por entrada, a que falhou não é ligada e diz por quê.
        let checked = self.expected.is_some();
        let mut failed = BTreeSet::new();
        let Some(program) = self.programs.get("claude").cloned() else {
            return Ok(());
        };
        let data = self.bundle.items[item].clone();
        let path = Path::new(&self.context.roots.claude).join("plugins");
        let known = export::read_json(&path.join("known_marketplaces.json"))?;
        let installed = export::read_json(&path.join("installed_plugins.json"))?;
        if checked {
            // O próprio CLI regrava os dois.
            for path in [Path::new(&self.context.roots.claude).join("settings.json"), path.join("installed_plugins.json")] {
                if path.exists() {
                    std::fs::copy(&path, files::backup_target(&path, &self.context.roots, &self.backups)?)?;
                }
            }
        }
        // A origem que vem junto do plugin, sem ser pedida, não troca a de mesmo nome daqui.
        let settings = export::read_json(&Path::new(&self.context.roots.claude).join("settings.json"))?;
        let along = |name: &String| self.expected.as_ref().is_some_and(|asked| !asked.contains_key(&format!("{item}/marketplace:{name}")));
        let kept: BTreeSet<String> = [&data["sources"], &data["extraKnownMarketplaces"]]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|origins| origins.keys())
            .filter(|name| along(name) && (known.get(name).is_some() || settings["extraKnownMarketplaces"].get(name).is_some()))
            .map(|name| format!("marketplace:{name}"))
            .collect();
        let sources: BTreeMap<_, _> = data["sources"].as_object().into_iter().flatten().collect();
        for (name, source) in sources {
            if known.get(name).is_some() || kept.contains(&format!("marketplace:{name}")) {
                continue;
            }
            let source = export::uncanon(source, &self.context.roots);
            let key = match source["source"].as_str() {
                Some("git" | "url") => "url",
                Some("github") => "repo",
                Some("directory" | "file") => "path",
                _ => "",
            };
            let Some(argument) = source[key].as_str().filter(|s| !s.is_empty()) else {
                self.warn(
                    item,
                    "config_sync_marketplace_unknown",
                    json!({"marketplace":name}),
                );
                self.fail_plugin(&mut failed, format!("marketplace:{name}"), "config_sync_marketplace_unknown", None);
                continue;
            };
            self.context
                .emit(json!({"phase":"install","item":item,"entry":format!("marketplace:{name}")}));
            let (ok, detail) = run(vec![
                program.clone(),
                "plugin".into(),
                "marketplace".into(),
                "add".into(),
                argument.into(),
            ])
            .await;
            if ok {
                self.changed(item, format!("marketplace:{name}"));
            } else {
                let detail = self.reason(&detail);
                self.warn(
                    item,
                    "config_sync_marketplace_failed",
                    json!({"marketplace":name,"detail":detail.as_deref().unwrap_or("")}),
                );
                self.fail_plugin(&mut failed, format!("marketplace:{name}"), "config_sync_marketplace_failed", detail);
            }
        }
        let enabled: BTreeMap<_, _> = data["enabledPlugins"]
            .as_object()
            .into_iter()
            .flatten()
            .collect();
        for (plugin, enabled) in enabled {
            // Desligado mas instalado também é ter o plugin; a cópia manual só leva o que está ligado.
            if !(checked || truthy(enabled)) || export::installed_for_user(&installed, plugin) {
                continue;
            }
            self.context
                .emit(json!({"phase":"install","item":item,"entry":format!("plugin:{plugin}")}));
            let (ok, detail) = run(vec![
                program.clone(),
                "plugin".into(),
                "install".into(),
                plugin.clone(),
            ])
            .await;
            if ok {
                self.changed(item, format!("plugin:{plugin}"));
            } else {
                let detail = self.reason(&detail);
                self.warn(
                    item,
                    "config_sync_plugin_failed",
                    json!({"plugin":plugin,"detail":detail.as_deref().unwrap_or("")}),
                );
                self.fail_plugin(&mut failed, format!("plugin:{plugin}"), "config_sync_plugin_failed", detail);
            }
        }
        if !checked {
            return Ok(());
        }
        self.plugin_settings(&failed.union(&kept).cloned().collect())?;
        for key in self.bundle.removed.get(item).cloned().unwrap_or_default() {
            let Some(plugin) = key.strip_prefix("plugin:") else { continue };
            if !export::installed_for_user(&installed, plugin) {
                self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: false });
                continue;
            }
            self.context.emit(json!({"phase":"install","item":item,"entry":key}));
            let command = ["plugin", "uninstall", "--keep-data", "-s", "user", "--", plugin].map(str::to_owned);
            let (ok, detail) = run(std::iter::once(program.clone()).chain(command).collect()).await;
            if !ok && detail.contains("unknown option") {
                // Sem a opção, a pasta de dados do plugin iria junto, e ela não está no backup.
                self.fail_plugin(&mut failed, key, "config_sync_claude_outdated", None);
                continue;
            }
            if !ok {
                let detail = self.reason(&detail);
                self.fail_plugin(&mut failed, key, "config_sync_plugin_failed", detail);
                continue;
            }
            // Desligado, e não ausente: o espelho das contas não tira delas o que falta no principal.
            files::edit_json(&Path::new(&self.context.roots.claude).join("settings.json"), &self.backups, |settings| {
                if !settings["enabledPlugins"].is_object() {
                    settings["enabledPlugins"] = json!({});
                }
                settings["enabledPlugins"][plugin] = json!(false);
                Ok(())
            })?;
            self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: true });
            self.changed(item, key);
        }
        Ok(())
    }

    fn fail_plugin(&mut self, failed: &mut BTreeSet<String>, key: String, code: &str, detail: Option<String>) {
        self.settle(&format!("claude_plugins/{key}"), Outcome::Refused { code: code.to_owned(), detail });
        failed.insert(key);
    }

    /// O `claude` lê as variáveis e os MCP desta máquina, e pode repetir o valor deles no erro. Sem conseguir lê-los, não há
    /// como garantir o texto.
    fn reason(&self, text: &str) -> Option<String> {
        let settings = export::read_json(&Path::new(&self.context.roots.claude).join("settings.json")).ok()?;
        let claude = export::read_json(&self.context.claude_json).ok()?;
        let mut known = Vec::new();
        texts(&settings["env"], &mut known);
        texts(&claude["mcpServers"], &mut known);
        // Valor menor não é segredo, e trocá-lo estragaria o texto.
        known.retain(|value| value.len() >= 4);
        known.sort_by_key(|value| std::cmp::Reverse(value.len()));
        reason(text, &known)
    }
}

fn texts(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(values) => values.iter().for_each(|value| texts(value, found)),
        Value::Object(values) => values.values().for_each(|value| texts(value, found)),
        _ => {}
    }
}
