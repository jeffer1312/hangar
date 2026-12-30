//! Instalação pelo CLI do destino, preservando os registros e avisos de cada plugin.
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::Path,
};

use serde_json::{Value, json};

use hangar_core::pycompat::truthy;

use crate::{
    Services, TakenFromAccount,
    apply::{ACCOUNTS_FAILED, Apply},
    bundle::{Error, Outcome, reason},
    files, source as export,
};

/// O Git desta máquina não tem login no site de onde a loja é baixada.
const LOGIN_MISSING: &str = "config_sync_marketplace_login";

/// O site só aceita a chave SSH desta máquina: o login do Git não ajuda.
const KEY_MISSING: &str = "config_sync_marketplace_key";

/// O `claude` só diz isto em texto, em inglês, e às vezes pela resposta do próprio Git.
fn closed_door(answer: &str) -> Option<&'static str> {
    let answer = answer.to_ascii_lowercase();
    let says = |texts: &[&str]| texts.iter().any(|text| answer.contains(text));
    if says(&["permission denied (publickey"]) {
        Some(KEY_MISSING)
    } else {
        says(&["authentication failed", "could not read username", "terminal prompts disabled"]).then_some(LOGIN_MISSING)
    }
}

/// O site de um endereço de Git, sem usuário, senha nem caminho. A porta fica no HTTPS, onde faz parte do login.
fn site(address: &str) -> &str {
    let (scheme, rest) = address.split_once("://").unwrap_or(("", address));
    let rest = rest.split('/').next().unwrap_or_default();
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    if scheme == "https" { host } else { host.split(':').next().unwrap_or_default() }
}

/// O que se passa ao `marketplace add` para esta origem, e o site dela.
fn address(source: &Value) -> Option<(&str, &str)> {
    let key = match source["source"].as_str() {
        Some("git" | "url") => "url",
        Some("github") => "repo",
        Some("directory" | "file") => "path",
        _ => return None,
    };
    let argument = source[key].as_str().filter(|text| !text.is_empty())?;
    Some((argument, match key {
        "url" => site(argument),
        "repo" => "github.com",
        _ => "",
    }))
}

impl<S: Services> Apply<S> {
    pub async fn apply_codex_config(&mut self) -> Result<(), Error> {
        let item = "codex";
        let mut config = export::uncanon(&self.bundle.items[item]["config"], &self.context.roots);
        let exact = self.bundle.restoring;
        let removed: Vec<String> = self.bundle.removed.get(item).into_iter().flatten().filter(|key| exact && key.starts_with("config:")).cloned().collect();
        for key in &removed {
            if !config.is_object() {
                config = json!({});
            }
            config[&key["config:".len()..]] = Value::Null;
        }
        if !truthy(&config) || !self.programs.contains_key("codex") {
            return Ok(());
        }
        // `get_mut`: o índice criaria a chave vazia, e a lista daqui seria apagada.
        if let Some(servers) = config.get_mut("mcp_servers").and_then(Value::as_object_mut) {
            for (name, server) in servers {
                if server.is_object() {
                    self.fix_commands(item, server, name);
                }
            }
        }
        let changed = self
            .services
            .edit_codex(&self.context, &self.backups, &config, exact)
            .await?;
        for key in removed {
            self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: true });
        }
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
        // A origem de cada loja daqui e por que não abriu.
        let mut closed: BTreeMap<String, (&str, String)> = BTreeMap::new();
        for (name, source) in sources {
            if known.get(name).is_some() {
                continue;
            }
            // Só nos ajustes, o programa ainda não a baixou, e nenhum plugin dela se instala: vai a origem daqui, não a que veio.
            let source = if kept.contains(&format!("marketplace:{name}")) {
                settings["extraKnownMarketplaces"][name]["source"].clone()
            } else {
                export::uncanon(source, &self.context.roots)
            };
            let Some((argument, site)) = address(&source) else {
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
            } else if let Some(code) = closed_door(&detail) {
                let site = site.to_owned();
                self.warn(item, code, json!({"marketplace":name,"site":site}));
                self.fail_plugin(&mut failed, format!("marketplace:{name}"), code, Some(site.clone()));
                closed.insert(name.clone(), (code, site));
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
                let shop = plugin.rsplit_once('@').map_or("", |(_, shop)| shop);
                // O repositório do plugin também pode pedir login; o site dele é o da loja, quando ela tem um.
                let own = closed_door(&detail).and_then(|code| {
                    let origin = [&known[shop]["source"], &data["sources"][shop]].into_iter().find(|source| source.is_object())?;
                    Some((code, address(origin)?.1.to_owned())).filter(|(_, site)| !site.is_empty())
                });
                let detail = self.reason(&detail);
                self.warn(
                    item,
                    "config_sync_plugin_failed",
                    json!({"plugin":plugin,"detail":detail.as_deref().unwrap_or("")}),
                );
                // Com a loja fechada, a resposta seria só que ela não existe aqui.
                let (code, detail) = match closed.get(shop).cloned().or(own) {
                    Some((code, site)) => (code, Some(site)),
                    None => ("config_sync_plugin_failed", detail),
                };
                self.fail_plugin(&mut failed, format!("plugin:{plugin}"), code, detail);
            }
        }
        if !checked {
            return Ok(());
        }
        self.plugin_settings(&failed.union(&kept).cloned().collect())?;
        for key in self.bundle.removed.get(item).cloned().unwrap_or_default() {
            if let Some(name) = key.strip_prefix("marketplace:").filter(|_| self.bundle.restoring) {
                let of = |plugin: &String| plugin.rsplit_once('@').is_some_and(|(_, of)| of == name);
                let used = installed["plugins"].as_object().is_some_and(|plugins| plugins.keys().any(of));
                if !used && !self.bundle.installed && known.get(name).is_some() {
                    let command = ["plugin", "marketplace", "remove", name].map(str::to_owned);
                    let (ok, detail) = run(std::iter::once(program.clone()).chain(command).collect()).await;
                    if !ok {
                        let detail = self.reason(&detail);
                        self.fail_plugin(&mut failed, key, "config_sync_marketplace_failed", detail);
                        continue;
                    }
                }
                if !used {
                    files::edit_json(&Path::new(&self.context.roots.claude).join("settings.json"), &self.backups, |settings| {
                        if let Some(origins) = settings.get_mut("extraKnownMarketplaces").and_then(Value::as_object_mut) {
                            origins.shift_remove(name);
                        }
                        Ok(())
                    })?;
                }
                self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: !used });
                continue;
            }
            let Some(plugin) = key.strip_prefix("plugin:") else { continue };
            if !export::installed_for_user(&installed, plugin) {
                self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: false });
                continue;
            }
            self.context.emit(json!({"phase":"install","item":item,"entry":key}));
            // As contas antes do programa: depois de uma queda no meio, o plugin ainda consta aqui, e o espelho o repõe nelas.
            // O valor não conta: plugin sai das contas ligado ou desligado.
            let gone = [(vec!["enabledPlugins".to_owned(), plugin.to_owned()], Value::Null)];
            let taken = match self.take_from_accounts("settings.json", &gone) {
                Ok(taken) => taken,
                Err(reason) => {
                    self.fail_plugin(&mut failed, key, ACCOUNTS_FAILED, Some(reason));
                    continue;
                }
            };
            let (ok, detail) = if self.bundle.installed {
                (true, String::new())
            } else {
                let command = ["plugin", "uninstall", "--keep-data", "-s", "user", "--", plugin].map(str::to_owned);
                run(std::iter::once(program.clone()).chain(command).collect()).await
            };
            if !ok {
                self.return_plugin(plugin, &taken);
            }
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
            let edited = files::edit_json(&Path::new(&self.context.roots.claude).join("settings.json"), &self.backups, |settings| {
                if let Some(enabled) = settings.get_mut("enabledPlugins").and_then(Value::as_object_mut) {
                    enabled.shift_remove(plugin);
                }
                Ok(())
            });
            if let Err(error) = edited {
                self.return_plugin(plugin, &taken);
                return Err(error);
            }
            self.clean_accounts(item, "settings.json", &gone);
            self.settle(&format!("{item}/{key}"), Outcome::Applied { stored: None, received: None, replaced: true });
            self.changed(item, key);
        }
        Ok(())
    }

    /// O plugin não saiu do principal: volta às contas. O programa pode tê-lo tirado dos ajustes antes de falhar, e aí não
    /// volta.
    fn return_plugin(&self, plugin: &str, taken: &[TakenFromAccount]) {
        let settings = export::read_json(&Path::new(&self.context.roots.claude).join("settings.json"));
        if settings.map_or(true, |settings| settings["enabledPlugins"].get(plugin).is_some()) {
            self.give_back_to_accounts("settings.json", taken);
        }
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

#[cfg(test)]
mod tests {
    use super::{KEY_MISSING, LOGIN_MISSING, closed_door, site};

    #[test]
    fn the_site_never_carries_the_user_the_password_or_the_path() {
        for address in ["ssh://git@git.example:22/loja.git", "git@git.example:grupo/loja.git", &format!("https://{}:{}@git.example/loja", "dona", "senha")] {
            assert_eq!(site(address), "git.example", "{address}");
        }
        assert_eq!(site(&format!("https://{}:{}@git.example:8443/loja.git", "dona", "senha")), "git.example:8443");
    }

    #[test]
    fn a_missing_key_is_not_a_missing_login() {
        assert_eq!(closed_door("git@git.example: Permission denied (publickey)."), Some(KEY_MISSING));
        assert_eq!(closed_door("HTTPS authentication failed for git.example"), Some(LOGIN_MISSING));
        assert_eq!(closed_door("repository not found"), None);
    }
}
