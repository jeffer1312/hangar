//! Aplicação ordenada; erros são por item, e todo arquivo substituído tem recuperação.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use hangar_core::pycompat::truthy;
use hangar_harness_hooks::status_line;

use crate::{
    ErasedFromAccounts, Services, TakenFromAccount,
    bundle::{Blob, Bundle, Error, Expected, Fingerprint, Outcome, hash, reason, warning},
    files, paths, rules,
    source::{self as export, Context, MACHINE_MCP, OWNED_SETTINGS},
};

/// Uma conta não deixou tirar dela o que ia sair do principal.
pub(crate) const ACCOUNTS_FAILED: &str = "config_sync_item_failed";

fn listed(accounts: &[String]) -> String {
    accounts.join("; ").chars().take(200).collect()
}

pub struct Apply<S> {
    pub context: Context,
    pub backups: PathBuf,
    pub bundle: Bundle,
    pub report: serde_json::Map<String, Value>,
    pub programs: BTreeMap<String, String>,
    pub services: S,
    /// `Some` só no caminho sozinho: entrada fora da lista, ou que já não tem o hash esperado, não é gravada.
    pub expected: Option<Expected>,
    pub outcomes: BTreeMap<String, Outcome>,
}
impl<S: Services> Apply<S> {
    pub fn new(
        context: Context,
        bundle: Bundle,
        stamp: &str,
        programs: BTreeMap<String, String>,
    ) -> Self {
        let services = S::new(&context);
        Self::with_services(context, bundle, stamp, programs, services)
    }
    pub fn with_services(
        context: Context,
        bundle: Bundle,
        stamp: &str,
        programs: BTreeMap<String, String>,
        services: S,
    ) -> Self {
        let backups = Path::new(&context.roots.home)
            .join(".hangar/config-sync/backups")
            .join(stamp);
        Self {
            context,
            backups,
            bundle,
            report: Default::default(),
            programs,
            services,
            expected: None,
            outcomes: Default::default(),
        }
    }
    /// O motivo de não gravar a entrada, conferido com o hash de agora (`current` traz as formas dele).
    pub fn verdict(&self, entry: &str, current: &[Option<&str>]) -> Option<Outcome> {
        match self.expected.as_ref()?.get(entry) {
            None => Some(Outcome::refused("config_sync_unexpected_entry")),
            Some(expected) if current.contains(&expected.as_deref()) => None,
            Some(_) => Some(Outcome::Stale),
        }
    }
    /// `verdict` da entrada de arquivos, que vale com ou sem a permissão de execução.
    pub fn verdict_of(&self, entry: &str, now: Option<&Fingerprint>) -> Option<Outcome> {
        match now {
            Some(print) => self.verdict(entry, &[Some(print.full.as_str()), Some(print.plain.as_str())]),
            None => self.verdict(entry, &[None]),
        }
    }
    pub fn settle(&mut self, entry: &str, outcome: Outcome) {
        if self.expected.is_some() {
            self.outcomes.insert(entry.to_owned(), outcome);
        }
    }
    fn removed(&self, item: &str) -> Vec<String> {
        self.bundle.removed.get(item).into_iter().flatten().cloned().collect()
    }
    pub fn result(&mut self, item: &str) -> &mut Value {
        self.report.entry(item).or_insert_with(||json!({"status":"same","changed":[],"warnings":self.bundle.warnings.get(item).cloned().unwrap_or_else(||json!([]))}))
    }
    pub fn warn(&mut self, item: &str, code: &str, params: Value) {
        self.result(item)["warnings"]
            .as_array_mut()
            .unwrap()
            .push(warning(code, params));
    }
    pub fn changed(&mut self, item: &str, key: impl Into<String>) {
        self.result(item)["changed"]
            .as_array_mut()
            .unwrap()
            .push(json!(key.into()));
    }
    pub fn blob(&self, member: &str, text: bool) -> Result<Blob, Error> {
        let blob = self
            .bundle
            .files
            .get(member)
            .ok_or_else(|| Error::invalid(format!("arquivo ausente no pacote: {member}")))?;
        if !text {
            return Ok(blob.clone());
        }
        let text = std::str::from_utf8(&blob.data).map_err(|e| Error::invalid(e.to_string()))?;
        Ok(Blob {
            data: paths::resolve(text, &self.context.roots).into_bytes(),
            mode: blob.mode,
        })
    }
    fn write(
        &mut self,
        item: &str,
        name: &str,
        dest: &Path,
        kind: &str,
        files: BTreeMap<String, Blob>,
        own_file: bool,
    ) -> Result<bool, Error> {
        let (changed, link) =
            files::write_entry(dest, kind, &files, own_file, &self.context.roots, &self.backups)?;
        if let Some(link) = link {
            self.warn(
                item,
                "config_sync_link_replaced",
                json!({"entry":name,"target":link.to_string_lossy()}),
            );
        }
        Ok(changed)
    }
    fn directory(&mut self, item: &str) -> Result<(), Error> {
        let data = self.bundle.items[item].clone();
        let roots = self.context.roots.clone();
        let claude = Path::new(&roots.claude);
        let skills = if item == "claude_skills" {
            export::own_skills(&roots)?
        } else {
            Default::default()
        };
        let hooks = export::own_hooks(&roots);
        let mut entries: Vec<_> = data["entries"].as_object().into_iter().flatten().collect();
        // O alvo entra antes do link que leva a ele.
        entries.sort_by_key(|(name, entry)| (entry["link"].is_string(), *name));
        for (name, entry) in entries {
            let full = format!("{item}/{name}");
            let rels = entry["files"]
                .as_array()
                .and_then(|files| files.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                .filter(|rels| !rels.iter().any(|rel| escapes(rel)));
            let (Some((folder, base)), Some(rels)) = (folder_entry(item, name), rels) else {
                self.warn(item, "config_sync_invalid_entry", json!({"entry":name}));
                self.settle(&full, Outcome::refused("config_sync_invalid_entry"));
                continue;
            };
            if folder == "skills" && skills.contains(base) {
                self.warn(item, "config_sync_hangar_skill_kept", json!({"entry":name}));
                self.settle(&full, Outcome::refused("config_sync_hangar_skill_kept"));
                continue;
            }
            if folder == "hooks" && hooks.contains(base) {
                continue;
            }
            let rule = item == rules::ITEM && name.ends_with(".md");
            // O pacote traz também o conteúdo: Hangar anterior não conhece `link` e grava a cópia, como sempre.
            let link = entry["link"]
                .as_str()
                .filter(|target| rule && target != name && target.ends_with(".md") && folder_entry(item, target).is_some())
                .map(|target| (target, claude.join(target)));
            let Some(before) = self.current(item, name, &full) else { continue };
            let dest = claude.join(name);
            let cycle = link.as_ref().is_some_and(|(_, at)| rules::leads_to(Path::new(&roots.home), claude, at, &dest));
            if self.expected.is_some() && link.as_ref().is_some_and(|(_, at)| cycle || !at.is_file()) {
                let code = if cycle { "config_sync_link_cycle" } else { "config_sync_link_target_missing" };
                self.settle(&full, Outcome::refused(code));
                continue;
            }
            // Só quem manda `plain` diz quais regras são link: de um Hangar anterior, o link daqui fica.
            let own_file = rule && link.is_none() && entry["plain"].is_string();
            let text: Vec<_> = entry["text"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut files = BTreeMap::new();
            let mut marked = BTreeMap::new();
            for rel in rels {
                let member = format!(
                    "files/{item}/{name}{}",
                    if rel.is_empty() {
                        String::new()
                    } else {
                        format!("/{rel}")
                    }
                );
                files.insert(rel.to_owned(), self.blob(&member, text.contains(&rel))?);
                if self.expected.is_some() && link.is_none() {
                    marked.insert(rel.to_owned(), self.blob(&member, false)?);
                }
            }
            if data["exec_unknown"] == true {
                keep_exec(&dest, &mut files);
            }
            let kind = entry["kind"].as_str().unwrap_or("dir");
            let mut lost = true;
            let changed = match &link {
                Some((target, at)) if at.is_file() && !cycle => {
                    // A cópia igual ao alvo vira o link sem perder nada.
                    lost = std::fs::read(&dest).ok() != std::fs::read(at).ok();
                    self.link_rule(item, name, target)?
                }
                _ if rule => self.write_rule(item, name, dest, kind, files, own_file)?,
                _ => self.write(item, name, &dest, kind, files, false)?,
            };
            if changed {
                self.changed(item, name);
            }
            if self.expected.is_some() {
                let received = match &link {
                    Some((target, _)) => Some(Fingerprint::link(target)),
                    None if rule && rules::is_root(name) => marked.get("").and_then(rules::fingerprint),
                    None => Some(Fingerprint::of(&marked)),
                };
                let stored = S::fingerprint(&self.context, item, name)?;
                let plain = self.context.exec_unknown || data["exec_unknown"] == true;
                let pick = |print: Option<Fingerprint>| print.map(|p| p.pick(plain).to_owned());
                let (stored, received, before) = (pick(stored), pick(received), pick(before));
                let replaced = lost && before.is_some() && before != stored;
                self.settle(&full, Outcome::Applied { stored, received, replaced });
            }
        }
        // Os eventos moram no `settings.json`: quem os apaga é `hooks`.
        for name in self.removed(item).into_iter().filter(|name| !name.starts_with(EVENT)) {
            let full = format!("{item}/{name}");
            if folder_entry(item, &name).is_none() {
                self.settle(&full, Outcome::refused("config_sync_invalid_entry"));
                continue;
            }
            let Some(before) = self.current(item, &name, &full) else { continue };
            if before.is_some() {
                remove_folder_entry(&self.context, &self.backups, item, &name)?;
                self.changed(item, name);
            }
            self.settle(&full, Outcome::Applied { stored: None, received: None, replaced: before.is_some() });
        }
        Ok(())
    }
    /// O impresso da entrada agora; `None` quando ela não pode ser gravada, com o motivo já anotado.
    fn current(&mut self, item: &str, name: &str, full: &str) -> Option<Option<Fingerprint>> {
        if self.expected.is_none() {
            return Some(None);
        }
        let (before, refused) = match S::fingerprint(&self.context, item, name) {
            Ok(before) => {
                let refused = self.verdict_of(full, before.as_ref());
                (before, refused)
            }
            Err(error) => (None, Some(Outcome::refused(error.code))),
        };
        match refused {
            Some(outcome) => {
                self.settle(full, outcome);
                None
            }
            None => Some(before),
        }
    }
    fn write_rule(
        &mut self,
        item: &str,
        name: &str,
        dest: PathBuf,
        kind: &str,
        mut files: BTreeMap<String, Blob>,
        own_file: bool,
    ) -> Result<bool, Error> {
        let claude = PathBuf::from(&self.context.roots.claude);
        let home = PathBuf::from(&self.context.roots.home);
        let dest = rules::destination(&claude, dest);
        if rules::is_root(name)
            && let Some(blob) = files.get_mut("")
            && let Ok(text) = std::str::from_utf8(&blob.data)
        {
            let here = std::fs::read_to_string(&dest).unwrap_or_default();
            // O bloco pode ter chegado noutro arquivo: o daqui continua no `CLAUDE.md`.
            let main = std::fs::read_to_string(claude.join("CLAUDE.md")).unwrap_or_default();
            let own = rules::block(&here).or_else(|| rules::block(text).and_then(|_| rules::block(&main)));
            let text = rules::with_block(text, own);
            blob.data = text.into_bytes();
        }
        // Antes de gravar: depois disso nenhuma leitura refaz a cópia por cima do que chegou.
        if own_file {
            rules::forget_copy(&home, name)?;
        }
        let changed = self.write(item, name, &dest, kind, files, own_file)?;
        rules::refresh_copies(&home, &claude)?;
        Ok(changed)
    }
    /// Deixa `name` como link para outra regra que já está aqui.
    fn link_rule(&mut self, item: &str, name: &str, target_name: &str) -> Result<bool, Error> {
        let claude = PathBuf::from(&self.context.roots.claude);
        let home = PathBuf::from(&self.context.roots.home);
        let (dest, target) = (claude.join(name), claude.join(target_name));
        let print = Fingerprint::link(target_name);
        if S::fingerprint(&self.context, item, name).ok().flatten() == Some(print) {
            rules::refresh_copies(&home, &claude)?;
            return Ok(false);
        }
        let own = std::fs::read_to_string(&dest).ok().and_then(|text| rules::block(&text).map(str::to_owned));
        let kept = if dest.is_symlink() || dest.exists() {
            let kept = files::backup_target(&dest, &self.context.roots, &self.backups)?;
            files::move_path(&dest, &kept)?;
            Some(kept)
        } else {
            None
        };
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Err(denied) = rules::link(name, &dest, target_name, &target) {
            if let Err(error) = rules::copy_link(&home, name, &dest, target_name, &target) {
                if let Some(kept) = kept {
                    files::move_path(&kept, &dest)?;
                }
                return Err(error);
            }
            self.warn(
                item,
                "config_sync_link_copied",
                json!({"entry":name,"target":target_name,"error":denied.to_string()}),
            );
        }
        // O bloco que estava no arquivo trocado pelo link passa para o alvo.
        if let Some(own) = own
            && let Ok(text) = std::fs::read_to_string(&target)
            && rules::block(&text).is_none()
        {
            let blob = Blob { data: rules::with_block(&text, Some(&own)).into_bytes(), mode: files::mode(&target)? };
            files::write_file(&rules::destination(&claude, target), &blob)?;
            rules::refresh_copies(&home, &claude)?;
        }
        Ok(true)
    }
    /// Um item `chave → valor`: a conferência do hash e a gravação acontecem na mesma trava do dono.
    fn values(&mut self, item: &str, data_key: &str) -> Result<(), Error> {
        let roots = self.context.roots.clone();
        let incoming: BTreeMap<String, Value> = self.bundle.items[item]
            .get(data_key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let removed = self.removed(item);
        let shared = self.expected.is_some();
        let mut changed = Vec::new();
        let mut outcomes = Vec::new();
        self.services.edit_values(&self.context, &self.bundle, item, &mut |current| {
            changed.clear();
            outcomes.clear();
            let mut next = current.clone();
            let of = |value: &Value| hash(&export::canon(value, &roots));
            for (key, marked) in &incoming {
                let full = format!("{item}/{key}");
                let before = current.get(key).map(of);
                if let Some(refused) = self.verdict(&full, &[before.as_deref()]) {
                    outcomes.push((full, refused));
                    continue;
                }
                let value = export::uncanon(marked, &roots);
                match self.services.accept_value(&self.context, item, key, value, &next, shared) {
                    Err(code) => outcomes.push((full, Outcome::refused(code))),
                    Ok(value) => {
                        let stored = of(&value);
                        let replaced = before.as_ref().is_some_and(|before| *before != stored);
                        if next.get(key) != Some(&value) {
                            changed.push(key.clone());
                            next.insert(key.clone(), value);
                        }
                        outcomes.push((full, Outcome::Applied { stored: Some(stored), received: Some(hash(marked)), replaced }));
                    }
                }
            }
            for key in &removed {
                let full = format!("{item}/{key}");
                let before = current.get(key).map(of);
                let refused = self.verdict(&full, &[before.as_deref()]);
                if refused.is_none() && next.shift_remove(key).is_some() {
                    changed.push(key.clone());
                }
                outcomes.push((full, refused.unwrap_or(Outcome::Applied { stored: None, received: None, replaced: before.is_some() })));
            }
            if !changed.is_empty() {
                for path in self.context.value_files(item) {
                    if path.exists() {
                        std::fs::copy(&path, files::backup_target(&path, &roots, &self.backups)?)?;
                    }
                }
                *current = next;
            }
            Ok(())
        })?;
        for key in changed {
            self.changed(item, key);
        }
        for (entry, outcome) in outcomes {
            if !shared && let Outcome::Refused { code, .. } = &outcome {
                let key = entry.split_once('/').map_or("", |(_, key)| key);
                self.warn(item, "config_sync_pref_rejected", json!({"key":key,"error":code}));
            }
            self.settle(&entry, outcome);
        }
        Ok(())
    }
    /// Os scripts que vêm junto de quem os usa. `false`: um deles difere do que há aqui, e ninguém pediu para trocá-lo; as
    /// entradas são recusadas e nada delas é gravado. Desfazendo, o que há aqui fica: cada script volta pela entrada dele.
    fn references(&mut self, item: &str) -> Result<bool, Error> {
        let data = self.bundle.items[item].clone();
        let roots = self.context.roots.clone();
        let refs: BTreeMap<_, _> = data["refs"].as_object().into_iter().flatten().collect();
        let mut scripts = Vec::new();
        for (marked, reference) in refs {
            let local = PathBuf::from(paths::resolve(marked, &roots));
            if marked.starts_with("⟦HANGAR⟧") {
                // A barra viaja apontando para o script Node, que saiu do Hangar: ausente é o esperado.
                if !local.exists() && !status_line::is_legacy(marked) {
                    self.warn(
                        item,
                        "config_sync_hangar_outdated",
                        json!({"file":local.to_string_lossy()}),
                    );
                }
                continue;
            }
            if !portable_ref(marked) {
                self.warn(item, "config_sync_invalid_entry", json!({"entry":marked}));
                continue;
            }
            let blob = self.blob(
                reference["member"]
                    .as_str()
                    .ok_or_else(|| Error::invalid("referência sem membro"))?,
                truthy(&reference["text"]),
            )?;
            scripts.push((marked, local, blob));
        }
        if self.bundle.restoring {
            scripts.retain(|(_, local, _)| local.symlink_metadata().is_err());
        } else if let Some(expected) = &self.expected {
            let kept = scripts.iter().find(|(marked, local, blob)| {
                // Pedido por si, o script já foi conferido com o hash que a pessoa viu.
                let asked = matches!(expected.get(&format!("{item}/ref:{marked}")), Some(Some(_)));
                !asked
                    && match std::fs::read(local) {
                        Ok(data) => data != blob.data,
                        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
                    }
            });
            if let Some((marked, ..)) = kept {
                self.refuse_script(item, marked);
                return Ok(false);
            }
        }
        for (marked, local, blob) in scripts {
            if self.write(item, marked, &local, "file", [(String::new(), blob)].into(), false)? {
                self.changed(item, local.to_string_lossy().into_owned());
            }
        }
        Ok(true)
    }
    /// Recusa tudo o que foi pedido do item por causa de um script que fica como está aqui.
    pub fn refuse_script(&mut self, item: &str, marked: &str) {
        let path = marked.replace("⟦CLAUDE⟧", "~/.claude").replace("⟦CODEX⟧", "~/.codex").replace("⟦HOME⟧", "~");
        let detail = reason(&path, &[]);
        let asked = self.expected.iter().flat_map(BTreeMap::keys).filter(|entry| entry.split_once('/').is_some_and(|(of, _)| of == item));
        let pending: Vec<String> = asked.filter(|entry| !self.outcomes.contains_key(*entry)).cloned().collect();
        for entry in pending {
            self.settle(&entry, Outcome::Refused { code: "config_sync_script_differs".to_owned(), detail: detail.clone() });
        }
    }
    pub(crate) fn fix_commands(&mut self, item: &str, value: &mut Value, place: &str) {
        // A barra do Hangar viaja na forma de antes; o destino que tem o subcomando grava o dele.
        if place == "statusLine"
            && value["command"].as_str().is_some_and(status_line::is_legacy)
            && let Some(command) = self.services.status_line_command()
        {
            value["command"] = json!(command);
        }
        if let Some(command) = value["command"].as_str() {
            let (command, missing) = paths::fix_programs(
                command,
                |name| self.programs.get(name).cloned(),
                |path| Path::new(path).exists(),
            );
            value["command"] = json!(command);
            for program in missing {
                self.warn(
                    item,
                    "config_sync_missing_program",
                    json!({"program":program,"where":place}),
                );
            }
        }
    }
    fn merge_at(
        &mut self,
        item: &str,
        path: &Path,
        key: Option<&str>,
        incoming: Value,
        prefix: &str,
    ) -> Result<(), Error> {
        let mut changed = Vec::new();
        files::edit_json(path, &self.backups, |current| {
            changed.clear();
            if let Some(key) = key {
                if incoming.as_object().is_some_and(|m| !m.is_empty()) {
                    if !current[key].is_object() {
                        current[key] = json!({});
                    }
                    merge(&mut current[key], &incoming, prefix, &mut changed);
                }
            } else {
                merge(current, &incoming, prefix, &mut changed);
            }
            Ok(())
        })?;
        for key in changed {
            self.changed(item, key);
        }
        Ok(())
    }
    /// Tira de `path` as entradas que a liberação manda apagar, conferidas na mesma trava. O objeto que as continha fica,
    /// mesmo vazio: o espelho das contas não tira delas o que falta no principal.
    fn erase_json(
        &mut self,
        item: &str,
        keys: &[String],
        path: &Path,
        read: impl Fn(&Value, &str) -> Option<Value>,
        take: impl Fn(&mut Value, &str),
    ) -> Result<(), Error> {
        if keys.is_empty() {
            return Ok(());
        }
        let roots = self.context.roots.clone();
        let file = if item == "claude_mcp" { ".claude.json" } else { "settings.json" };
        let mut outcomes = Vec::new();
        let mut gone = Vec::new();
        let mut taken = Vec::new();
        let mut busy = None;
        let edited = files::edit_json(path, &self.backups, |settings| {
            // O arquivo mudou no meio e a decisão recomeça: o que já saiu das contas volta antes.
            self.give_back_to_accounts(file, &std::mem::take(&mut taken));
            outcomes.clear();
            gone.clear();
            for key in keys {
                let entry = format!("{item}/{key}");
                let value = read(settings, key);
                let before = value.as_ref().map(|value| hash(&export::canon(value, &roots)));
                let refused = self.verdict(&entry, &[before.as_deref()]);
                if refused.is_none() && before.is_some() {
                    gone.extend(mirrored(&entry).map(|(_, path)| path).zip(value));
                    take(settings, key);
                }
                let applied = Outcome::Applied { stored: None, received: None, replaced: before.is_some() };
                outcomes.push((key.clone(), refused.unwrap_or(applied)));
            }
            // As contas antes do principal: depois de uma queda aqui, ele ainda tem o valor, e o espelho o repõe nelas.
            taken = self.take_from_accounts(file, &gone).map_err(|reason| {
                busy = Some(reason);
                Error::new(ACCOUNTS_FAILED, "conta ocupada", json!({}))
            })?;
            Ok(())
        });
        if let Err(error) = edited {
            // A troca pode falhar já com o arquivo novo no lugar: o que saiu do principal não volta às contas.
            if let Ok(now) = export::read_json(path) {
                for (_, values) in &mut taken {
                    values.retain(|(at, _)| at.iter().try_fold(&now, |found, key| found.get(key)).is_some());
                }
            }
            self.give_back_to_accounts(file, &taken);
            let Some(reason) = busy else { return Err(error) };
            for (key, outcome) in outcomes {
                let erasing = matches!(outcome, Outcome::Applied { replaced: true, .. });
                let failed = Outcome::Refused { code: ACCOUNTS_FAILED.to_owned(), detail: Some(reason.clone()) };
                self.settle(&format!("{item}/{key}"), if erasing { failed } else { outcome });
            }
            return Ok(());
        }
        self.clean_accounts(item, file, &gone);
        for (key, outcome) in outcomes {
            if matches!(outcome, Outcome::Applied { replaced: true, .. }) {
                self.changed(item, key.as_str());
            }
            self.settle(&format!("{item}/{key}"), outcome);
        }
        Ok(())
    }
    /// Tira das contas antes do principal, tudo ou nada: com uma delas ocupada, as outras recebem de volta. `Err`: o motivo.
    pub(crate) fn take_from_accounts(&self, file: &str, gone: &[(Vec<String>, Value)]) -> Result<Vec<TakenFromAccount>, String> {
        if gone.is_empty() {
            return Ok(Vec::new());
        }
        let ErasedFromAccounts { taken, blocked, .. } = self.services.erase_from_accounts(&self.context, file, gone, &self.bundle.spared);
        if blocked.is_empty() {
            return Ok(taken);
        }
        self.give_back_to_accounts(file, &taken);
        Err(listed(&blocked))
    }
    pub(crate) fn give_back_to_accounts(&self, file: &str, taken: &[TakenFromAccount]) {
        if !taken.is_empty() {
            self.services.give_back_to_accounts(&self.context, file, taken);
        }
    }
    /// Com o principal já sem os valores: uma sessão que abriu no meio pode tê-los copiado de volta.
    pub(crate) fn clean_accounts(&mut self, item: &str, file: &str, gone: &[(Vec<String>, Value)]) {
        if gone.is_empty() {
            return;
        }
        let ErasedFromAccounts { unread, blocked, .. } = self.services.erase_from_accounts(&self.context, file, gone, &self.bundle.spared);
        let missed = [unread, blocked].concat();
        if !missed.is_empty() {
            self.warn(item, "config_sync_after_failed", json!({"step":"accounts","error":listed(&missed)}));
        }
    }
    fn hooks(&mut self) -> Result<(), Error> {
        let item = "claude_hooks";
        let data = self.bundle.items[item].clone();
        let roots = self.context.roots.clone();
        let own = export::own_hooks(&roots);
        let mut incoming = export::uncanon(&data["hooks"], &roots);
        if !incoming.is_null()
            && !incoming.as_object().is_some_and(|events| {
                events.values().all(|groups| {
                    groups.as_array().is_some_and(|groups| {
                        groups.iter().all(|group| {
                            group
                                .get("hooks")
                                .and_then(Value::as_array)
                                .is_some_and(|hooks| hooks.iter().all(Value::is_object))
                        })
                    })
                })
            })
        {
            return Err(Error::invalid("grupos de hooks inválidos no pacote"));
        }
        self.directory(item)?;
        if !self.references(item)? {
            return Ok(());
        }
        for (event, groups) in incoming.as_object_mut().into_iter().flatten() {
            for group in groups.as_array_mut().into_iter().flatten() {
                for hook in group["hooks"].as_array_mut().into_iter().flatten() {
                    self.fix_commands(item, hook, event);
                }
            }
        }
        let mut status = data
            .get("statusLine")
            .filter(|v| v.is_object())
            .map(|v| export::uncanon(v, &roots));
        if let Some(status) = &mut status {
            self.fix_commands(item, status, "statusLine");
        }
        // Sem o comando desta máquina a barra ficaria no script Node, que não existe mais: a de cá fica.
        let status = status.filter(|status| {
            let gone = status["command"].as_str().is_some_and(status_line::is_legacy);
            if gone {
                self.settle(&format!("{item}/statusLine"), Outcome::refused("config_sync_item_failed"));
                self.warn(item, "config_sync_item_failed", json!({"error":"statusLine"}));
            }
            !gone
        });
        let mut changed = Vec::new();
        let mut replaced = Vec::new();
        files::edit_json(
            &Path::new(&roots.claude).join("settings.json"),
            &self.backups,
            |settings| {
                changed.clear();
                replaced.clear();
                let mut current = if settings["hooks"].is_object() {
                    settings["hooks"].clone()
                } else {
                    json!({})
                };
                let ordered: BTreeMap<_, _> = incoming.as_object().into_iter().flatten().collect();
                for (event, groups) in ordered {
                    let mut new = export::split_hooks(&current[event], &own, true, S::is_own_hook);
                    new.as_array_mut()
                        .unwrap()
                        .extend(groups.as_array().into_iter().flatten().cloned());
                    let commands = |groups: &Value| {
                        groups
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|g| g["hooks"].as_array().into_iter().flatten())
                            .filter_map(|h| h["command"].as_str())
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    };
                    let arriving = commands(groups);
                    let leaving = commands(&export::split_hooks(
                        &current[event],
                        &own,
                        false,
                        S::is_own_hook,
                    ));
                    for command in leaving {
                        if !arriving.contains(&command) {
                            replaced.push(warning("config_sync_hook_replaced",json!({"event":event,"command":command.chars().take(120).collect::<String>()})));
                        }
                    }
                    let old = if truthy(&current[event]) {
                        current[event].clone()
                    } else {
                        json!([])
                    };
                    if new != old {
                        changed.push(format!("hooks:{event}"));
                    }
                    if new.as_array().is_some_and(|a| !a.is_empty()) {
                        current[event] = new;
                    } else {
                        current.as_object_mut().unwrap().shift_remove(event);
                    }
                }
                if !current.as_object().unwrap().is_empty() || settings.get("hooks").is_some() {
                    settings["hooks"] = current;
                }
                if let Some(status) = &status {
                    if settings.get("statusLine") != Some(status) {
                        settings["statusLine"] = status.clone();
                        changed.push("statusLine".into());
                    }
                }
                Ok(())
            },
        )?;
        for key in changed {
            self.changed(item, key);
        }
        self.result(item)["warnings"]
            .as_array_mut()
            .unwrap()
            .extend(replaced);
        let events: Vec<String> = self.removed(item).into_iter().filter(|key| key.starts_with(EVENT)).collect();
        let groups = |settings: &Value, key: &str, hangar: bool| {
            let groups = export::split_hooks(&settings["hooks"][&key[EVENT.len()..]], &own, hangar, S::is_own_hook);
            groups.as_array().is_some_and(|groups| !groups.is_empty()).then_some(groups)
        };
        let path = Path::new(&roots.claude).join("settings.json");
        self.erase_json(item, &events, &path, |settings, key| groups(settings, key, false), |settings, key| {
            // Os hooks do Hangar no mesmo evento ficam.
            let kept = groups(settings, key, true);
            let Some(hooks) = settings["hooks"].as_object_mut() else { return };
            match kept {
                Some(kept) => hooks.insert(key[EVENT.len()..].to_owned(), kept),
                None => hooks.shift_remove(&key[EVENT.len()..]),
            };
        })?;
        let status: Vec<String> = self.removed(item).into_iter().filter(|key| key == "statusLine" && self.bundle.restoring).collect();
        self.erase_json(item, &status, &path, |settings, key| settings.get(key).cloned(), shift)
    }
    /// Os plugins ligados e as origens deles no `settings.json`, menos os de `except`.
    pub(crate) fn plugin_settings(&mut self, except: &BTreeSet<String>) -> Result<(), Error> {
        let item = "claude_plugins";
        let data = self.bundle.items[item].clone();
        let roots = self.context.roots.clone();
        let mut changed = Vec::new();
        files::edit_json(&Path::new(&roots.claude).join("settings.json"), &self.backups, |current| {
            changed.clear();
            for (key, prefix) in [("enabledPlugins", "plugin:"), ("extraKnownMarketplaces", "marketplace:")] {
                let mut incoming = export::uncanon(&data[key], &roots);
                if let Some(incoming) = incoming.as_object_mut() {
                    incoming.retain(|name, _| !except.contains(&format!("{prefix}{name}")));
                }
                if incoming.as_object().is_some_and(|m| !m.is_empty()) {
                    if !current[key].is_object() {
                        current[key] = json!({});
                    }
                    merge(&mut current[key], &incoming, prefix, &mut changed);
                }
            }
            Ok(())
        })?;
        for key in changed {
            self.changed(item, key);
        }
        Ok(())
    }
    pub fn apply_item(&mut self, item: &str) -> Result<(), Error> {
        let data = self.bundle.items[item].clone();
        let roots = self.context.roots.clone();
        let settings = Path::new(&roots.claude).join("settings.json");
        match item {
            "claude_instructions" | "claude_skills" | "claude_agents" => self.directory(item),
            "claude_hooks" => self.hooks(),
            "claude_env" => {
                self.merge_at(item, &settings, Some("env"), export::uncanon(&data["env"], &roots), "")?;
                let removed = self.removed(item);
                self.erase_json(item, &removed, &settings, |settings, key| settings["env"].get(key).cloned(), |settings, key| {
                    if let Some(env) = settings["env"].as_object_mut() {
                        env.shift_remove(key);
                    }
                })
            }
            "claude_settings" => {
                let mut incoming = export::uncanon(&data["settings"], &roots);
                if let Some(map) = incoming.as_object_mut() {
                    map.retain(|k, _| !OWNED_SETTINGS.contains(&k.as_str()));
                }
                self.merge_at(item, &settings, None, incoming, "")?;
                let removed: Vec<String> = self.removed(item).into_iter().filter(|key| !OWNED_SETTINGS.contains(&key.as_str())).collect();
                self.erase_json(item, &removed, &settings, |settings, key| settings.get(key).cloned(), shift)
            }
            "engines" => self.values(item, "engines"),
            "api_keys" => {
                // Na cópia manual as máquinas podem nunca ter acertado os ids: a mesma chave não entra duas vezes.
                if self.expected.is_none()
                    && let Some(keys) = data["values"].as_object()
                {
                    self.context.owners()?.adopt_key_ids(keys)?;
                }
                self.values(item, "values")
            }
            "hangar_settings" => self.values(item, "values"),
            "claude_mcp" => {
                if !self.references(item)? {
                    return Ok(());
                }
                let mut incoming = export::uncanon(&data["servers"], &roots);
                if let Some(map) = incoming.as_object_mut() {
                    map.retain(|k, _| !MACHINE_MCP.contains(&k.as_str()));
                    for (name, server) in map {
                        self.fix_commands(item, server, name);
                    }
                }
                let claude_json = self.context.claude_json.clone();
                self.merge_at(item, &claude_json, Some("mcpServers"), incoming, "")?;
                let removed: Vec<String> = self.removed(item).into_iter().filter(|key| !MACHINE_MCP.contains(&key.as_str())).collect();
                self.erase_json(item, &removed, &claude_json, |claude, key| claude["mcpServers"].get(key).cloned(), |claude, key| {
                    if let Some(servers) = claude["mcpServers"].as_object_mut() {
                        servers.shift_remove(key);
                    }
                })
            }
            "claude_plugins" => {
                // Conferido entrada por entrada, o plugin só conta como ligado depois de instalado (`install_plugins_with`).
                if self.expected.is_none() {
                    self.plugin_settings(&BTreeSet::new())?;
                }
                if !self.programs.contains_key("claude") {
                    self.warn(
                        item,
                        "config_sync_missing_program",
                        json!({"program":"claude","where":"plugins"}),
                    );
                }
                Ok(())
            }
            "hangar_appearance" => self.appearance(),
            "hangar_prefs" => self.preferences(),
            "codex" => {
                if let Some(agents) = data.get("agents_md").filter(|v| v.is_object()) {
                    let blob = self.blob(
                        agents["member"]
                            .as_str()
                            .ok_or_else(|| Error::invalid("AGENTS.md sem membro"))?,
                        truthy(&agents["text"]),
                    )?;
                    if self.write(
                        item,
                        "AGENTS.md",
                        &Path::new(&roots.codex).join("AGENTS.md"),
                        "file",
                        [(String::new(), blob)].into(),
                        false,
                    )? {
                        self.changed(item, "AGENTS.md");
                    }
                }
                if truthy(&data["config"]) && !self.programs.contains_key("codex") {
                    self.warn(
                        item,
                        "config_sync_missing_program",
                        json!({"program":"codex","where":"config.toml"}),
                    );
                }
                Ok(())
            }
            "claude_accounts" => self.apply_accounts(),
            _ => Err(Error::invalid("item desconhecido")),
        }
    }
    fn apply_accounts(&mut self) -> Result<(), Error> {
        let item = "claude_accounts";
        let data = self.bundle.items[item]["accounts"].clone();
        let ordered: BTreeMap<_, _> = data.as_object().into_iter().flatten().collect();
        for (name, entry) in ordered {
            if !S::valid_account_name(name) || !entry.is_object() {
                self.warn(item, "config_sync_invalid_entry", json!({"entry":name}));
                continue;
            }
            if let Err(error) = S::apply_account(self, name, entry) {
                self.warn(item, "config_sync_account_failed", json!({"account":name,"error":error.message.chars().take(200).collect::<String>()}));
            }
        }
        Ok(())
    }
    fn preferences(&mut self) -> Result<(), Error> {
        S::apply_preferences(self)?;
        let item = "hangar_prefs";
        for key in self.removed(item) {
            if ["placement", "worktrees"].contains(&key.as_str()) {
                self.remove_preference_file(item, &key)?;
            }
        }
        // O padrão de quem não tem o arquivo só vale na cópia manual: no caminho sozinho, o arquivo sumiu de lá depois da decisão.
        let sent = |key: &str| {
            let data = &self.bundle.items[item];
            let absent = data["defaults"].as_array().is_some_and(|keys| keys.iter().any(|sent| sent == key));
            data.get(key).filter(|_| self.expected.is_none() || !absent).cloned()
        };
        let (placement, worktrees) = (sent("placement"), sent("worktrees"));
        if let Some(value) = placement {
            self.placement(item, value)?;
        }
        if let Some(settings) = worktrees {
            use hangar_workspace::worktree_settings::{self, WorktreeSettings};
            let roots = self.context.worktree_roots();
            let home = self.context.worktree_home.clone();
            // Como as outras preferências: recusada aqui não desfaz as que já foram gravadas.
            let parsed =
                serde_json::from_value::<WorktreeSettings>(export::uncanon(&settings, &roots))
                    .map_err(|e| e.to_string())
                    .and_then(|s| s.location_path(&home).map(|_| s).map_err(|e| e.to_string()));
            let entry = "hangar_prefs/worktrees";
            let received = hash(&settings);
            let settings = match parsed {
                Ok(settings) => settings,
                Err(error) => {
                    self.warn(item, "config_sync_pref_rejected",
                        json!({"key":"worktrees","error":error.chars().take(200).collect::<String>()}));
                    self.settle(entry, Outcome::refused("config_sync_pref_rejected"));
                    return Ok(());
                }
            };
            let path = home.join(".hangar/worktree-settings.json");
            let print = |value: &WorktreeSettings| hash(&export::canon(&json!(value), &roots));
            let mut before = None;
            let mut refused = None;
            let changed = worktree_settings::locked(&path, || {
                let current = WorktreeSettings::load_at(&path)?;
                // Sem arquivo vale o padrão, mas a entrada não existe: gravar o padrão que veio a cria.
                before = path.exists().then(|| print(&current));
                refused = self.verdict(entry, &[before.as_deref()]);
                if refused.is_some() || current == settings && (self.expected.is_none() || before.is_some()) {
                    return Ok(false);
                }
                if path.exists() {
                    let backup = files::backup_target(&path, &roots, &self.backups)
                        .map_err(|e| hangar_workspace::error(503, e.to_string()))?;
                    std::fs::copy(&path, backup)
                        .map_err(|e| hangar_workspace::error(503, e.to_string()))?;
                }
                worktree_settings::write_json(&path, &settings)?;
                Ok(true)
            })
            .map_err(|e| Error::new("config_sync_runtime_failed", e.to_string(), json!({})))?;
            if changed {
                self.changed(item, "worktrees");
            }
            let stored = Some(print(&settings));
            let replaced = before.is_some() && before != stored;
            self.settle(entry, refused.unwrap_or(Outcome::Applied { stored, received: Some(received), replaced }));
        }
        Ok(())
    }
    /// `worktrees` e `placement` são um arquivo cada: apagar é tirar o arquivo, com a cópia no backup.
    fn remove_preference_file(&mut self, item: &str, key: &str) -> Result<(), Error> {
        if key == "worktrees" {
            let path = self.context.worktree_home.join(".hangar/worktree-settings.json");
            let mut outcome = Ok(());
            hangar_workspace::worktree_settings::locked(&path, || {
                outcome = self.remove_locked_file(item, key, &path, worktrees_hash);
                Ok(())
            })
            .map_err(|e| Error::new("config_sync_runtime_failed", e.to_string(), json!({})))?;
            return outcome;
        }
        let home = PathBuf::from(&self.context.roots.home);
        let _lock = hangar_placement::store::lock(&home)?;
        self.remove_locked_file(item, key, &hangar_placement::store::path(&home), placement_hash)
    }
    /// Com a trava do arquivo na mão de quem chama.
    fn remove_locked_file(
        &mut self,
        item: &str,
        key: &str,
        path: &Path,
        hash_of: fn(&Context) -> Result<Option<String>, Error>,
    ) -> Result<(), Error> {
        let entry = format!("{item}/{key}");
        let before = hash_of(&self.context)?;
        if let Some(refused) = self.verdict(&entry, &[before.as_deref()]) {
            self.settle(&entry, refused);
            return Ok(());
        }
        if before.is_some() {
            files::remove_entry(path, &self.context.roots, &self.backups)?;
            self.changed(item, key);
        }
        self.settle(&entry, Outcome::Applied { stored: None, received: None, replaced: before.is_some() });
        Ok(())
    }
    /// As regras do balanceamento, iguais em todas as máquinas; recusada só avisa, como as outras preferências.
    fn placement(&mut self, item: &str, value: Value) -> Result<(), Error> {
        use hangar_placement::{PlacementConfig, store};
        let entry = "hangar_prefs/placement";
        let received = hash(&value);
        let home = std::path::PathBuf::from(&self.context.roots.home);
        let parsed = serde_json::from_value::<PlacementConfig>(value)
            .map_err(|e| e.to_string())
            .and_then(|config| {
                store::validate(&config)
                    .map(|()| config)
                    .map_err(|e| e.to_string())
            });
        let config =
            match parsed {
                Ok(config) => config,
                Err(error) => {
                    self.warn(item, "config_sync_pref_rejected",
                    json!({"key":"placement","error":error.chars().take(200).collect::<String>()}));
                    self.settle(entry, Outcome::refused("config_sync_pref_rejected"));
                    return Ok(());
                }
            };
        // A mesma trava da rota: a edição salva no meio da conferência não some.
        let _lock = store::lock(&home)?;
        let before = if self.expected.is_some() { placement_hash(&self.context)? } else { None };
        if let Some(refused) = self.verdict(entry, &[before.as_deref()]) {
            self.settle(entry, refused);
            return Ok(());
        }
        let stored = Some(hash(&json!(config)));
        let replaced = before.is_some() && before != stored;
        let outcome = Outcome::Applied { stored, received: Some(received), replaced };
        // Destino ilegível também é trocado: a cópia de segurança guarda o que estava lá.
        let path = store::path(&home);
        if store::load(&home).is_ok_and(|current| current == config) && (self.expected.is_none() || path.exists()) {
            self.settle(entry, outcome);
            return Ok(());
        }
        if path.exists() {
            std::fs::copy(
                &path,
                files::backup_target(&path, &self.context.roots, &self.backups)?,
            )?;
        }
        store::write(&home, &config)
            .map_err(|e| Error::new("config_sync_runtime_failed", format!("{e:?}"), json!({})))?;
        self.changed(item, "placement");
        self.settle(entry, outcome);
        Ok(())
    }
    fn appearance(&mut self) -> Result<(), Error> {
        let item = "hangar_appearance";
        let data = self.bundle.items[item].clone();
        let folder = self.context.native.clone();
        let target = folder.join("appearance.json");
        let mut image_changed = false;
        if data["background"].is_object() {
            {
                let blob = self.blob("files/hangar_appearance/background-image", false)?;
                let name =
                    export::background_name(data["background"]["name"].as_str().unwrap_or(""));
                for (name, blob) in [
                    ("background-image", blob),
                    (
                        "background-name",
                        Blob {
                            data: name.into_bytes(),
                            mode: 0o644,
                        },
                    ),
                ] {
                    image_changed |= self.write(
                        item,
                        name,
                        &folder.join(name),
                        "file",
                        [(String::new(), blob)].into(),
                        false,
                    )?;
                }
                if image_changed {
                    self.changed(item, "background-image");
                }
            }
        }
        let mut incoming = data["native"].clone();
        if let Some(map) = incoming.as_object_mut() {
            map.retain(|k, _| !export::NATIVE_LOCAL.contains(&k.as_str()));
        }
        let mut changed = Vec::new();
        if incoming.as_object().is_some_and(|m| !m.is_empty()) {
            files::edit_json(&target, &self.backups, |current| {
                changed.clear();
                merge(current, &incoming, "", &mut changed);
                Ok(())
            })?;
            if !changed.is_empty() {
                self.changed(item, "appearance.json");
            }
        }
        if image_changed && changed.is_empty() && target.exists() {
            std::fs::File::open(&target)?.set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::now())
                    .set_accessed(std::time::SystemTime::now()),
            )?;
        }
        Ok(())
    }
    pub fn finish_item(&mut self, item: &str, result: Result<(), Error>) {
        if let Err(error) = result {
            self.result(item)["status"] = json!("failed");
            self.warn(
                item,
                "config_sync_item_failed",
                json!({"item":item,"error":error.message.chars().take(300).collect::<String>()}),
            );
        } else {
            let changed = self.result(item)["changed"]
                .as_array()
                .is_some_and(|a| !a.is_empty());
            self.result(item)["status"] = json!(if changed { "applied" } else { "same" });
        }
    }
    pub fn report(&self) -> Value {
        json!({"items":self.report,"backup":if self.backups.exists(){self.backups.to_string_lossy().into_owned()}else{String::new()}})
    }
}
/// O hash das preferências de worktrees; sem arquivo a entrada não existe, embora o padrão valha.
pub fn worktrees_hash(context: &Context) -> Result<Option<String>, Error> {
    let path = context.worktree_home.join(".hangar/worktree-settings.json");
    if !path.exists() {
        return Ok(None);
    }
    let settings = hangar_workspace::worktree_settings::WorktreeSettings::load_at(&path)
        .map_err(|e| Error::new("config_sync_invalid_json", e.to_string(), json!({})))?;
    Ok(Some(hash(&export::canon(&json!(settings), &context.worktree_roots()))))
}
pub fn placement_hash(context: &Context) -> Result<Option<String>, Error> {
    let home = Path::new(&context.roots.home);
    if !hangar_placement::store::path(home).exists() {
        return Ok(None);
    }
    let config = hangar_placement::store::load(home)
        .map_err(|e| Error::new("config_sync_invalid_json", e.to_string(), json!({})))?;
    Ok(Some(hash(&json!(config))))
}
/// Os hooks de um evento, no `settings.json`.
const EVENT: &str = "hooks:";

/// Onde a cópia de cada conta guarda o valor da entrada: o arquivo na pasta dela e o caminho dentro dele. `None`: o espelho
/// leva o objeto inteiro, ou a entrada não vai às contas.
pub fn mirrored(entry: &str) -> Option<(&'static str, Vec<String>)> {
    let (item, key) = entry.split_once('/')?;
    let (file, parent) = match item {
        "claude_env" => ("settings.json", Some("env")),
        "claude_plugins" if key.starts_with("plugin:") => ("settings.json", Some("enabledPlugins")),
        "claude_mcp" if !key.starts_with(REF) => (".claude.json", Some("mcpServers")),
        "claude_settings" => ("settings.json", None),
        "claude_hooks" if key == "statusLine" => ("settings.json", None),
        _ => return None,
    };
    let name = key.strip_prefix("plugin:").filter(|_| item == "claude_plugins").unwrap_or(key);
    Some((file, parent.into_iter().chain([name]).map(str::to_owned).collect()))
}
fn shift(settings: &mut Value, key: &str) {
    if let Some(settings) = settings.as_object_mut() {
        settings.shift_remove(key);
    }
}

/// A liberação "apagar" vale para esta entrada. Ficam de fora o que o Hangar também grava (a barra do Claude, os servidores
/// dele), o Codex, e o que só acompanha outra entrada.
pub fn can_delete(entry: &str) -> bool {
    let Some((item, key)) = entry.split_once('/') else { return false };
    match item {
        "claude_instructions" | "claude_skills" | "claude_agents" | "claude_env" => true,
        "engines" | "api_keys" | "hangar_prefs" | "hangar_settings" => true,
        "claude_hooks" => key.starts_with(EVENT) || folder_entry(item, key).is_some(),
        "claude_plugins" => key.starts_with("plugin:"),
        "claude_mcp" => !key.starts_with(REF) && !MACHINE_MCP.contains(&key),
        "claude_settings" => !OWNED_SETTINGS.contains(&key),
        _ => false,
    }
}
const REF: &str = "ref:";
/// O script que acompanha um hook ou um MCP pode ser gravado e tirado daqui.
fn portable_ref(marked: &str) -> bool {
    let rest = marked.split_once('⟧').map_or(marked, |(_, rest)| rest).replace('\\', "/");
    ["⟦CLAUDE⟧", "⟦CODEX⟧", "⟦HOME⟧"].iter().any(|root| marked.starts_with(root))
        && !rest.split('/').any(|part| part == "..")
        && !export::never_ref(marked)
}
/// Onde fica, nesta máquina, a entrada que é um arquivo ou uma pasta; `None` para o que é valor dentro de um arquivo.
pub fn place(roots: &paths::Roots, entry: &str) -> Option<PathBuf> {
    let (item, key) = entry.split_once('/')?;
    if let Some(marked) = key.strip_prefix(REF) {
        return portable_ref(marked).then(|| PathBuf::from(paths::resolve(marked, roots)));
    }
    if entry == "codex/AGENTS.md" {
        return Some(Path::new(&roots.codex).join(key));
    }
    folder_entry(item, key).map(|_| Path::new(&roots.claude).join(key))
}
/// O arquivo que a aplicação de `bundle` vai trocar ou tirar: a regra que é link para fora do conjunto é gravada no alvo.
pub fn landing(roots: &paths::Roots, entry: &str, bundle: &Bundle) -> Option<PathBuf> {
    let at = place(roots, entry)?;
    let (item, key) = entry.split_once('/')?;
    let link = bundle.items.get(item).is_some_and(|data| data["entries"][key]["link"].is_string());
    let erased = bundle.removed.get(item).is_some_and(|keys| keys.contains(key));
    Some(if item == rules::ITEM && !link && !erased { rules::destination(Path::new(&roots.claude), at) } else { at })
}
/// Desfazer uma entrada que é arquivo ou pasta: `from`, o que a gravação pôs no backup, volta para `at`; sem ele, o que está
/// em `at` sai. Sem conferência: quem chama já viu que o que está aqui é o que o lote deixou.
pub fn put_back(context: &Context, backups: &Path, entry: &str, at: &Path, from: Option<&Path>) -> Result<(), Error> {
    let Some((item, key)) = entry.split_once('/') else { return Err(Error::invalid("entrada sem item")) };
    let roots = &context.roots;
    if let Some(from) = from {
        files::put_back(at, from, roots, backups)?;
    } else if at.symlink_metadata().is_ok() {
        if folder_entry(item, key).is_some() {
            remove_folder_entry(context, backups, item, key)?;
        } else {
            files::remove_entry(at, roots, backups)?;
        }
        // A pasta criada só para o script contaria como uma skill vazia.
        if key.starts_with(REF) {
            let kept = [&roots.home, &roots.claude, &roots.codex].map(Path::new);
            let mut folder = at.parent();
            while let Some(empty) = folder.filter(|folder| folder.starts_with(kept[0]) && !kept.contains(folder)) {
                if std::fs::remove_dir(empty).is_err() {
                    break;
                }
                folder = empty.parent();
            }
        }
    }
    if item == rules::ITEM {
        let home = Path::new(&roots.home);
        rules::forget_copy(home, key)?;
        rules::refresh_copies(home, Path::new(&roots.claude))?;
    }
    Ok(())
}
/// A mesma skill em `~/.agents/skills`, de onde os outros agentes a leem: apagada só a do Claude, eles continuariam com ela.
fn shared_skill(roots: &paths::Roots, item: &str, dest: &Path) -> Option<PathBuf> {
    let shared = Path::new(&roots.home).join(".agents/skills").join(dest.file_name()?);
    let same = |a: &Path, b: &Path| a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b));
    // As duas pastas de skills podem ser uma só.
    (item == "claude_skills" && same(dest, &shared) && !same(dest.parent()?, shared.parent()?)).then_some(shared)
}
fn remove_folder_entry(context: &Context, backups: &Path, item: &str, name: &str) -> Result<(), Error> {
    let dest = Path::new(&context.roots.claude).join(name);
    let own = (item == rules::ITEM && rules::is_root(name) && !dest.is_symlink())
        .then(|| std::fs::read_to_string(&dest).ok())
        .flatten()
        .and_then(|text| rules::block(&text).map(str::to_owned));
    match shared_skill(&context.roots, item, &dest) {
        // O backup guarda a pasta no lugar do link: é dela que o desfazer precisa.
        Some(folder) if !folder.is_symlink() => {
            let kept = files::backup_target(&dest, &context.roots, backups)?;
            let link = kept.with_file_name(format!(".link-{}", dest.file_name().unwrap_or_default().to_string_lossy()));
            files::move_path(&dest, &link)?;
            if let Err(error) = files::move_path(&folder, &kept) {
                files::move_path(&link, &dest)?;
                return Err(error);
            }
        }
        shared => {
            if let Some(link) = shared {
                files::remove_entry(&link, &context.roots, backups)?;
            }
            files::remove_entry(&dest, &context.roots, backups)?;
        }
    }
    // O bloco do Hangar não é da regra apagada.
    if let Some(own) = own {
        files::write_file(&dest, &Blob { data: rules::with_block("", Some(&own)).into_bytes(), mode: 0o644 })?;
    }
    Ok(())
}
/// A pasta e o nome de uma entrada de arquivos, quando ela pode existir no item.
fn folder_entry<'a>(item: &str, name: &'a str) -> Option<(&'a str, &'a str)> {
    let allowed: &[&str] = match item {
        rules::ITEM => rules::FOLDERS,
        "claude_skills" => &["skills"],
        "claude_agents" => &["agents", "commands", "output-styles"],
        "claude_hooks" => &["hooks"],
        _ => &[],
    };
    let (folder, base) = name.rsplit_once('/').unwrap_or(("", name));
    ((allowed.contains(&folder) || item == rules::ITEM && folder.is_empty())
        && !base.is_empty()
        && ![".", ".."].contains(&base)
        && (item != rules::ITEM || rules::accepts(folder, base))
        && !escapes(name))
    .then_some((folder, base))
}
/// O pacote veio de quem não enxerga a permissão de execução: a que o arquivo já tem aqui fica.
fn keep_exec(dest: &Path, files: &mut BTreeMap<String, Blob>) {
    for (rel, blob) in files {
        let path = if rel.is_empty() { dest.to_owned() } else { dest.join(rel) };
        if let Ok(mode) = files::mode(&path) {
            blob.mode |= mode & 0o111;
        }
    }
}
pub fn escapes(path: &str) -> bool {
    path.contains('\\')
        || path.starts_with('/')
        || path.split('/').any(|p| p == "..")
        || path.as_bytes().get(1) == Some(&b':')
}
pub fn merge(current: &mut Value, incoming: &Value, prefix: &str, changed: &mut Vec<String>) {
    for (key, value) in incoming.as_object().into_iter().flatten() {
        if current.get(key).unwrap_or(&Value::Null) != value {
            changed.push(format!("{prefix}{key}"));
            current[key] = value.clone();
        }
    }
}
