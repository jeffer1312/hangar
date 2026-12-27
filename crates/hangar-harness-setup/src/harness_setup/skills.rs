//! Materializa as fontes conhecidas sem substituir arquivos ou links pessoais.
use hangar_accounts_service::accounts::environment::AccountEnvironment;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
static LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;

pub struct RebuildReport {
    pub stats: Value,
    pub errors: BTreeMap<String, String>,
}

fn children(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    match fs::metadata(path) {
        Ok(meta) if !meta.is_dir() => return Ok(vec![]),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
        _ => {}
    }
    let mut entries = fs::read_dir(path)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}
pub(crate) fn skills(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(children(path)?
        .into_iter()
        .filter(|p| p.join("SKILL.md").is_file())
        .collect())
}
/// Os plugins ligados e desligados no Claude. `None`: ele não guarda a lista, e vale tudo o que está instalado.
fn enabled_plugins(home: &Path) -> std::io::Result<Option<BTreeMap<String, bool>>> {
    let path = home.join(".claude/settings.json");
    let raw = match hangar_core::fs::read_replaced(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        raw => raw?,
    };
    let invalid = |detail: String| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, format!("Configuração do Claude inválida ({}): {detail}", path.display()))
    };
    let settings: Value = serde_json::from_slice(&raw).map_err(|error| invalid(error.to_string()))?;
    let Some(plugins) = settings.get("enabledPlugins") else { return Ok(None) };
    let plugins = plugins.as_object().ok_or_else(|| invalid("enabledPlugins não é um objeto".into()))?;
    Ok(Some(plugins.iter().map(|(id, on)| (id.clone(), hangar_core::pycompat::truthy(on))).collect()))
}
fn installed_skills(home: &Path, enabled: Option<&BTreeMap<String, bool>>) -> std::io::Result<Vec<PathBuf>> {
    let registry = home.join(".claude/plugins/installed_plugins.json");
    let bytes = match fs::read(&registry) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let invalid = |detail: String| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Registro de plugins instalados inválido ({}): {detail}", registry.display()),
        )
    };
    let installed: Value =
        serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
    let plugins = installed
        .get("plugins")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("sem o objeto plugins".into()))?;
    // O link precisa cair dentro de `roots`: fora dele a ponte o toma por pessoal e nunca o troca.
    let cache = home.join(".claude/plugins/cache");
    let canonical_cache = match fs::canonicalize(&cache) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for (id, entries) in plugins {
        let entries = entries
            .as_array()
            .ok_or_else(|| invalid(format!("{id} não é uma lista")))?;
        let mut paths = Vec::new();
        for entry in entries {
            let path = entry
                .get("installPath")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty())
                .ok_or_else(|| invalid(format!("{id} sem installPath")))?;
            let user = entry.get("scope").and_then(Value::as_str).is_none_or(|scope| scope == "user");
            paths.push((!user, path));
        }
        // O que só um projeto instalou é ligado na configuração dele, que não se lê daqui.
        let project = paths.iter().all(|(project, _)| *project);
        if enabled.is_some_and(|enabled| !enabled.get(id).copied().unwrap_or(project)) {
            continue;
        }
        // A instalação do usuário vence a de um projeto quando as versões divergem.
        paths.sort_by_key(|(project, _)| *project);
        for (_, path) in paths {
            let path = Path::new(path);
            if path.starts_with(&cache) {
                found.extend(skills(&path.join("skills"))?);
                continue;
            }
            let canonical = match fs::canonicalize(path) {
                Ok(path) => path,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if let Ok(relative) = canonical.strip_prefix(&canonical_cache) {
                found.extend(skills(&cache.join(relative).join("skills"))?);
            }
        }
    }
    Ok(found)
}
pub(crate) fn roots(env: &AccountEnvironment, repo: &Path) -> Vec<PathBuf> {
    vec![
        env.home.join(".claude/skills"),
        repo.join("skills"),
        env.home.join(".claude/plugins/cache"),
        env.home.join(".claude/plugins/marketplaces"),
        env.home.join(".agents/skills"),
    ]
}
pub fn sources(
    env: &AccountEnvironment,
    repo: &Path,
) -> std::io::Result<BTreeMap<String, PathBuf>> {
    let mut result = BTreeMap::new();
    let enabled = enabled_plugins(&env.home)?;
    for (i, root) in roots(env, repo).iter().enumerate() {
        let mut found = Vec::new();
        match i {
            2 => found = installed_skills(&env.home, enabled.as_ref())?,
            3 => {
                for market in children(root)? {
                    let name = market.file_name().unwrap_or_default().to_string_lossy();
                    let on = |(id, on): (&String, &bool)| *on && id.rsplit_once('@').is_some_and(|(_, of)| of == name);
                    if enabled.as_ref().is_some_and(|enabled| !enabled.iter().any(on)) {
                        continue;
                    }
                    found.extend(skills(&market.join("skills"))?);
                }
            }
            _ => found = skills(root)?,
        }
        for source in found {
            if let Some(name) = source.file_name() {
                let name = name.to_string_lossy().into_owned();
                if i == 1 && !hangar_optional_skills::skill_enabled(&env.home, &name) {
                    continue;
                }
                // Link gerenciado pelo Hangar em ~/.claude/skills ou ~/.agents/skills aponta para
                // repo/skills: pula aqui para que i == 1 entregue o alvo direto (sem salto duplo)
                // e respeite o filtro de skills opcionais.
                if i != 1 && hangar_optional_skills::is_managed_skill_link(&env.home, repo, &source) {
                    continue;
                }
                result.entry(name).or_insert(source);
            }
        }
    }
    Ok(result)
}
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}
fn managed(path: &Path, roots: &[PathBuf]) -> bool {
    let Ok(link) = fs::read_link(path) else {
        return false;
    };
    let link = normalized(&if link.is_absolute() {
        link
    } else {
        path.parent().unwrap().join(link)
    });
    roots.iter().any(|root| link.starts_with(normalized(root)))
}
/// Pasta do plugin pmedico que o PPC instala adaptado no Antigravity e no Kimi, com a marca da cópia.
const PPC_PLUGIN: &str = "pmedico";
const PPC_COPY_MARK: &str = ".pmedico-copia.json";
/// Com a cópia do PPC no cliente (`copy`), a skill que ela já traz fica fora da ponte: o cliente a
/// listaria duas vezes, e o atalho abre a versão sem as adaptações da cópia. A que a cópia ainda não
/// tem continua pela ponte até o PPC atualizá-la.
fn rebuild_bridge(
    bridge: &Path,
    copy: Option<PathBuf>,
    sources: &BTreeMap<String, PathBuf>,
    roots: &[PathBuf],
    dry: bool,
) -> std::io::Result<(Value, Vec<(String, std::io::Error)>)> {
    let Some(copy) = copy.filter(|dir| dir.join(PPC_COPY_MARK).is_file()) else {
        return rebuild_one(bridge, sources, roots, dry);
    };
    let mut sources = sources.clone();
    sources.retain(|name, _| !copy.join("skills").join(name).join("SKILL.md").is_file());
    rebuild_one(bridge, &sources, roots, dry)
}
fn agy_ppc_copy(home: &Path) -> PathBuf {
    hangar_antigravity::Account::default().plugins_dir(home).join(PPC_PLUGIN)
}
/// Os links da pasta que apontam para dentro das fontes; o resto é da pessoa.
pub(crate) fn managed_links(bridge: &Path, roots: &[PathBuf]) -> std::io::Result<Vec<PathBuf>> {
    Ok(children(bridge)?.into_iter().filter(|p| managed(p, roots)).collect())
}
/// Pasta de skills do CLI na conta padrão: o `agy` a lê sozinho, um nível, sem lista na config.
pub fn agy_bridge(home: &Path) -> PathBuf {
    hangar_antigravity::Account::default().data_dir(home).join("skills")
}
/// Tira o atalho sem tocar no destino; no Windows o de pasta (symlink ou junção) só sai por `remove_dir`.
fn remove_link(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
            return fs::remove_dir(path);
        }
    }
    fs::remove_file(path)
}
fn link(path: &Path, source: &Path, roots: &[PathBuf]) -> std::io::Result<()> {
    let directory = tempfile::Builder::new()
        .prefix(".hangar-skill-")
        .tempdir_in(path.parent().unwrap())?;
    let temporary = directory.path().join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(source, &temporary)?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(source, &temporary)?;
    #[cfg(windows)]
    let mut previous = None;
    if fs::symlink_metadata(path).is_ok() {
        if !managed(path, roots) {
            let _ = fs::remove_file(&temporary);
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "entrada pessoal preservada",
            ));
        }
        // O rename do Windows não substitui atalho de pasta existente (os error 5).
        #[cfg(windows)]
        {
            previous = fs::read_link(path).ok();
            remove_link(path)?;
        }
    }
    let result = fs::rename(&temporary, path);
    if result.is_err() {
        let _ = fs::remove_file(temporary);
        // A troca que falha depois de remover devolve o atalho antigo, para a skill não sumir até a próxima passada.
        #[cfg(windows)]
        if let Some(previous) = previous {
            let _ = std::os::windows::fs::symlink_dir(previous, path);
        }
    }
    result
}
/// Erro na pasta da ponte aborta; o de uma skill volta na lista, conta em `erro` e não para as outras.
fn rebuild_one(
    bridge: &Path,
    sources: &BTreeMap<String, PathBuf>,
    roots: &[PathBuf],
    dry: bool,
) -> std::io::Result<(Value, Vec<(String, std::io::Error)>)> {
    let mut result = json!({"criados":0,"trocados":0,"removidos":0,"mantidos":0,"pulados_reais":0});
    let mut failures = Vec::new();
    let mut existing: BTreeMap<String, PathBuf> = children(bridge)?
        .into_iter()
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    for (name, path) in existing.clone() {
        if !managed(&path, roots) {
            if sources.contains_key(&name) {
                result["pulados_reais"] = json!(result["pulados_reais"].as_u64().unwrap() + 1);
            }
            continue;
        }
        if !sources.contains_key(&name) || !path.exists() {
            match if dry { Ok(()) } else { remove_link(&path) } {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => failures.push((name.clone(), e)),
                _ => result["removidos"] = json!(result["removidos"].as_u64().unwrap() + 1),
            }
            existing.remove(&name);
        }
    }
    if !dry {
        fs::create_dir_all(bridge)?;
    }
    for (name, source) in sources {
        let path = bridge.join(name);
        // O atalho que já falhou ao sair falharia de novo na troca: conta uma vez só.
        if existing.get(name).is_some_and(|p| !managed(p, roots)) || failures.iter().any(|(failed, _)| failed == name) {
            continue;
        }
        let same = path.is_symlink()
            && fs::canonicalize(&path)
                .ok()
                .zip(fs::canonicalize(source).ok())
                .is_some_and(|(a, b)| a == b);
        let field = if same {
            "mantidos"
        } else if path.is_symlink() {
            "trocados"
        } else if fs::symlink_metadata(&path).is_err() {
            "criados"
        } else {
            "pulados_reais"
        };
        if !dry && ["criados", "trocados"].contains(&field) {
            if let Err(error) = link(&path, source, roots) {
                failures.push((name.clone(), error));
                continue;
            }
        }
        result[field] = json!(result[field].as_u64().unwrap() + 1);
    }
    if !failures.is_empty() {
        result["erro"] = json!(failures.len());
    }
    Ok((result, failures))
}
fn failure_summary(bridge: &Path, failures: &[(String, std::io::Error)]) -> String {
    let shown: Vec<_> = failures
        .iter()
        .take(3)
        .map(|(name, error)| format!("{name}: {error}"))
        .collect();
    format!(
        "{}: {} skills sem atualizar ({})",
        bridge.display(),
        failures.len(),
        shown.join("; ")
    )
}
/// Estatística da ponte; a falha, inteira ou de algumas skills, vai ao log e a `errors`.
fn record(
    target: &str,
    bridge: &Path,
    outcome: std::io::Result<(Value, Vec<(String, std::io::Error)>)>,
    errors: &mut BTreeMap<String, String>,
) -> Value {
    match outcome {
        Ok((stats, failures)) => {
            if let Some((_, first)) = failures.first() {
                let summary = failure_summary(bridge, &failures);
                tracing::warn!(code = "skills_bridge_failed", target, error = first as &dyn std::error::Error, summary = %summary,
                    "Falha ao atualizar skills");
                errors.insert(target.into(), summary);
            }
            stats
        }
        Err(error) => {
            tracing::warn!(code = "skills_bridge_failed", target, error = &error as &dyn std::error::Error, "Falha ao atualizar skills");
            errors.insert(target.into(), format!("{}: {error}", bridge.display()));
            json!({"erro":1})
        }
    }
}
pub fn rebuild(env: &AccountEnvironment, repo: &Path, dry: bool) -> Value {
    rebuild_report(env, repo, dry).stats
}

pub fn rebuild_report(env: &AccountEnvironment, repo: &Path, dry: bool) -> RebuildReport {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let sources = match sources(env, repo) {
        Ok(sources) => sources,
        Err(error) => {
            tracing::warn!(code = "skills_sources_unreadable", error = &error as &dyn std::error::Error, "Varredura de fontes incompleta; espelhos preservados");
            return RebuildReport {
                stats: json!({"fontes":{"erro":1}}),
                errors: BTreeMap::from([("fontes".into(),format!("{}: {error}",env.home.display()))]),
            };
        }
    };
    if sources.is_empty() {
        tracing::warn!("Nenhuma fonte de skills encontrada; espelhos preservados");
        return RebuildReport { stats: json!({}), errors: BTreeMap::new() };
    }
    let roots = roots(env, repo);
    let mut result = json!({});
    let mut errors = BTreeMap::new();
    for (target, relative, copy) in [("pi", ".pi/agent", None), ("kimi", ".kimi-code", Some("plugins/managed"))] {
        let parent = env.home.join(relative);
        if !parent.is_dir() {
            continue;
        }
        let bridge = parent.join("skills-bridge");
        let copy = copy.map(|plugins| parent.join(plugins).join(PPC_PLUGIN));
        let outcome = rebuild_bridge(&bridge, copy, &sources, &roots, dry);
        let ran = outcome.is_ok();
        result[target] = record(target, &bridge, outcome, &mut errors);
        if ran {
            match bridge_configured(env, target) {
                Ok(Some(false)) => {
                    let verb = if dry { "seria montada" } else { "foi montada" };
                    tracing::warn!(
                        "{} não está na config do {target} — a ponte {verb} mas o {target} não vai ler. Adicione o caminho à lista de skills dele.",
                        parent.join("skills-bridge").display()
                    );
                }
                Err(error) => {
                    tracing::warn!(target,%error,"Configuração ilegível; não deu para conferir a lista de skills")
                }
                _ => {}
            }
        }
        tracing::info!(target,stats=%result[target],"Skills conferidas");
    }
    // Só a pasta que já existe: ligar é o conserto, a subida nunca a cria.
    let (target, bridge) = ("antigravity", agy_bridge(&env.home));
    if bridge.is_dir() {
        let outcome = rebuild_bridge(&bridge, Some(agy_ppc_copy(&env.home)), &sources, &roots, dry);
        result[target] = record(target, &bridge, outcome, &mut errors);
        tracing::info!(target,stats=%result[target],"Skills conferidas");
    }
    RebuildReport { stats: result, errors }
}

/// Cria a pasta do Antigravity e a preenche; sem fonte nenhuma não cria nada.
pub fn rebuild_agy(env: &AccountEnvironment, repo: &Path) -> Result<Value, String> {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let sources = sources(env, repo).map_err(|error| format!("{}: {error}", env.home.display()))?;
    if sources.is_empty() {
        return Err("nenhuma fonte de skills encontrada".into());
    }
    let bridge = agy_bridge(&env.home);
    fs::create_dir_all(&bridge).map_err(|error| format!("{}: {error}", bridge.display()))?;
    let (stats, failures) = rebuild_bridge(&bridge, Some(agy_ppc_copy(&env.home)), &sources, &roots(env, repo), false)
        .map_err(|error| format!("{}: {error}", bridge.display()))?;
    if failures.is_empty() {
        Ok(stats)
    } else {
        Err(failure_summary(&bridge, &failures))
    }
}

pub fn bridge_configured(env: &AccountEnvironment, target: &str) -> Result<Option<bool>, String> {
    let (relative, file, key) = match target {
        "pi" => (".pi/agent", "settings.json", "skills"),
        "kimi" => (".kimi-code", "config.toml", "extra_skill_dirs"),
        _ => return Err("harness desconhecido".into()),
    };
    let root = env.home.join(relative);
    let raw = match fs::read_to_string(root.join(file)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let data: Value = if target == "pi" {
        serde_json::from_str(&raw).map_err(|e| e.to_string())?
    } else {
        toml::from_str(&raw).map_err(|e| e.to_string())?
    };
    let bridge = normalized(&root.join("skills-bridge"));
    Ok(Some(
        data[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|value| {
                let value = if value == "~" {
                    env.home.to_string_lossy().into_owned()
                } else if let Some(tail) = value
                    .strip_prefix("~/")
                    .or_else(|| value.strip_prefix("~\\"))
                {
                    env.home.join(tail).to_string_lossy().into_owned()
                } else {
                    value.to_owned()
                };
                let re = regex::Regex::new(r"\$\{([^}]+)\}|\$([A-Za-z0-9_]+)").unwrap();
                let expanded = re.replace_all(&value, |captures: &regex::Captures| {
                    let key = captures
                        .get(1)
                        .or_else(|| captures.get(2))
                        .unwrap()
                        .as_str();
                    env.base
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| captures[0].to_owned())
                });
                let expanded = if cfg!(windows) {
                    let percent = regex::Regex::new(r"%%|%([^%]+)%").unwrap();
                    percent
                        .replace_all(&expanded, |captures: &regex::Captures| {
                            captures.get(1).map_or_else(
                                || "%".to_owned(),
                                |key| {
                                    env.base
                                        .get(key.as_str())
                                        .cloned()
                                        .unwrap_or_else(|| captures[0].to_owned())
                                },
                            )
                        })
                        .into_owned()
                } else {
                    expanded.into_owned()
                };
                normalized(Path::new(&expanded)) == bridge
            }),
    ))
}