//! Leituras do painel conservam a credencial no servidor e publicam apenas nomes.
use super::health::{self, item, read, read_toml};
use hangar_accounts_service::accounts::{AccountService, Provider, environment::AccountEnvironment};
use hangar_accounts_service::engines::mirrors;
use hangar_core::orq_codec::codec;
use hangar_core::pycompat::truthy;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};
const OAUTH: &str = "openai-codex";
pub fn codex_login(env: &AccountEnvironment) -> bool {
    truthy(&read(&env.codex_default.join("auth.json"))["tokens"]["refresh_token"])
}
pub fn oauth_saved(env: &AccountEnvironment) -> bool {
    let data = read(&env.home.join(".hangar/auth/openai-codex.json"));
    ["access", "refresh", "id_token", "expires_ms", "account_id"]
        .iter()
        .all(|key| data.get(*key).is_some())
}
pub fn present(env: &AccountEnvironment, cli: &str) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let result = (|| -> Result<(), String> {
        match cli {
            "pi" => {
                let dir = env.home.join(".pi/agent");
                let auth =
                    std::fs::read_to_string(dir.join("auth.json")).map_err(|e| e.to_string())?;
                let auth = codec::loads(&auth).ok_or("auth.json inválido")?;
                let auth = crate::config_sync::runtime_values::ValueGuard(auth);
                let map = auth.as_object().ok_or("auth.json não é objeto")?;
                names.extend(map.keys().cloned());
                let models = read(&dir.join("models.json"));
                if let Some(map) = models["providers"].as_object() {
                    names.extend(map.keys().cloned());
                }
            }
            "omp" => {
                let path = env.omp_directories()?.agent_dir.join("agent.db");
                if path.is_file() {
                    let db = rusqlite::Connection::open_with_flags(
                        path,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                    )
                    .map_err(|e| e.to_string())?;
                    let mut statement = db
                        .prepare(
                            "select provider from auth_credentials where disabled_cause is null",
                        )
                        .map_err(|e| e.to_string())?;
                    let rows = statement
                        .query_map([], |r| r.get::<_, String>(0))
                        .map_err(|e| e.to_string())?;
                    for row in rows {
                        names.insert(row.map_err(|e| e.to_string())?);
                    }
                }
            }
            "kimi" | "codex" => {
                let data = read_toml(&super::files::directory(env, cli).join("config.toml"))?;
                if let Some(map) = data
                    .get(if cli == "kimi" {
                        "providers"
                    } else {
                        "model_providers"
                    })
                    .and_then(toml::Value::as_table)
                {
                    names.extend(map.keys().map(|name| {
                        if cli == "kimi" {
                            name.strip_prefix("managed:").unwrap_or(name).to_owned()
                        } else {
                            name.clone()
                        }
                    }));
                }
                if cli == "codex" && codex_login(env) {
                    names.insert(OAUTH.into());
                }
            }
            _ => {}
        }
        Ok(())
    })();
    if let Err(error) = result {
        if error.ends_with("não é objeto") {
            return Err(error);
        }
        tracing::debug!(%error,"credenciais do harness não puderam ser lidas");
    }
    Ok(names)
}
pub fn available(env: &AccountEnvironment, cli: &str) -> Vec<(String, Option<Value>)> {
    let mut out: Vec<(String, Option<Value>)> = Vec::new();
    // O Kimi fica só com os provedores dele: nenhum motor falta lá.
    if cli == "kimi" {
        return out;
    }
    let engines = hangar_accounts_service::engines::store::state(env).0;
    for (name, data) in &engines {
        let base = data["base_url"].as_str().unwrap_or("");
        if base.is_empty() || !truthy(&data["api_key"]) {
            continue;
        }
        let target = if matches!(cli, "pi" | "omp") {
            mirrors::builtin(base).unwrap_or(name)
        } else {
            name
        };
        let value = Some(json!({"nome":name,"base_url":base,"api_key":data["api_key"]}));
        if let Some((_, old)) = out.iter_mut().find(|(name, _)| name == target) {
            *old = value;
        } else {
            out.push((target.into(), value));
        }
    }
    if oauth_saved(env) || codex_login(env) {
        if let Some((_, value)) = out.iter_mut().find(|(name, _)| name == OAUTH) {
            *value = None;
        } else {
            out.push((OAUTH.into(), None));
        }
    }
    out
}
pub fn credentials(env: &AccountEnvironment, cli: &str) -> Result<Value, String> {
    let names = present(env, cli)?;
    let mut absent: Vec<_> = available(env, cli)
        .into_iter()
        .map(|(name, _)| name)
        .filter(|n| !names.contains(n))
        .collect();
    absent.sort();
    let names = if names.is_empty() {
        "—".into()
    } else {
        names.into_iter().collect::<Vec<_>>().join(", ")
    };
    Ok(if absent.is_empty() {
        item(
            "credenciais",
            Some(true),
            "credenciais_ok",
            None,
            false,
            &[("tem", names)],
        )
    } else {
        item(
            "credenciais",
            Some(false),
            "credenciais_faltam",
            Some(&format!("sync:{cli}")),
            false,
            &[("tem", names), ("faltam", absent.join(", "))],
        )
    })
}

pub fn accounts(service: &AccountService) -> Result<Value, String> {
    let names: Vec<_> = service
        .snapshot(Provider::Claude)
        .map_err(|e| e.message)?
        .into_iter()
        .map(|a| a.id)
        .collect();
    Ok(if names.is_empty() {
        item("contas", Some(true), "so_conta_padrao", None, false, &[])
    } else {
        item(
            "contas",
            Some(true),
            "contas_ok",
            Some("contas"),
            false,
            &[("n", names.len().to_string()), ("lista", names.join(", "))],
        )
    })
}
pub fn plugins(env: &AccountEnvironment) -> Result<Value, String> {
    let path = env.home.join(".claude/settings.json");
    let Some(data) = health::read_json(&path).filter(|d| d.is_object()) else {
        return Ok(item("plugins", None, "config_ilegivel", None, false, &[]));
    };
    let mut names = Vec::new();
    if truthy(&data["enabledPlugins"]) {
        let enabled = data["enabledPlugins"]
            .as_object()
            .ok_or("enabledPlugins não é objeto")?;
        names.extend(
            enabled
                .iter()
                .filter(|(_, v)| truthy(v))
                .map(|(n, _)| n.split('@').next().unwrap_or(n).to_owned()),
        );
    }
    names.sort();
    let warnings =
        match hangar_accounts_service::accounts::claude_config::check_plugins(&env.home, &env.home.join(".claude")) {
            Ok(v) => v,
            Err(_) => return Ok(item("plugins", None, "config_ilegivel", None, false, &[])),
        };
    Ok(if warnings.is_empty() {
        item(
            "plugins",
            Some(true),
            "plugins_ok",
            None,
            false,
            &[("n", names.len().to_string()), ("lista", names.join(", "))],
        )
    } else {
        item(
            "plugins",
            Some(false),
            "plugins_com_problema",
            None,
            false,
            &[
                ("n", warnings.len().to_string()),
                ("lista", warnings.join("; ")),
            ],
        )
    })
}
pub fn kimi_hooks(env: &AccountEnvironment, _repo: &Path) -> Result<Value, String> {
    let data = read_toml(&super::files::directory(env, "kimi").join("config.toml"))?;
    let hooks = data.get("hooks").and_then(toml::Value::as_array);
    let missing = super::kimi_hooks::ENTRIES.iter().filter(|&&(event, matcher, mode)| {
        !hooks.into_iter().flatten().any(|entry| {
            entry.get("event").and_then(toml::Value::as_str) == Some(event)
                // Sem filtro vale para toda ferramenta, como no instalador.
                && (entry.get("matcher").is_none() || entry.get("matcher").and_then(toml::Value::as_str) == matcher)
                && entry.get("command").and_then(toml::Value::as_str).is_some_and(|c| super::kimi_hooks::installed(&env.home, c, mode))
        })
    }).count();
    Ok(if missing == 0 {
        item("hooks", Some(true), "hooks_ok", None, false, &[("n", super::kimi_hooks::ENTRIES.len().to_string())])
    } else {
        item("hooks", Some(false), "faltam_n", Some("hooks-kimi"), false, &[("n", missing.to_string())])
    })
}
pub fn skills(env: &AccountEnvironment, repo: &Path, cli: &str) -> Result<Value, String> {
    if !matches!(cli, "pi" | "kimi") {
        return Ok(item("skills", None, "sem_ponte", None, false, &[]));
    }
    let bridge = env.home.join(if cli == "pi" {
        ".pi/agent/skills-bridge"
    } else {
        ".kimi-code/skills-bridge"
    });
    if !bridge.is_dir() {
        return Ok(item(
            "skills",
            Some(false),
            "ponte_ausente",
            Some("skills"),
            false,
            &[],
        ));
    }
    let links = std::fs::read_dir(&bridge)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|e| e.path())
        .filter(|p| p.is_symlink())
        .collect::<Vec<_>>();
    let dead = links.iter().filter(|p| !p.exists()).count();
    if dead > 0 {
        return Ok(item(
            "skills",
            Some(false),
            "links_pendurados",
            Some("skills"),
            false,
            &[("n", dead.to_string()), ("total", links.len().to_string())],
        ));
    }
    match super::skills::bridge_configured(env, cli) {
        Ok(Some(false)) => {
            return Ok(item(
                "skills",
                Some(false),
                "ponte_fora_da_config",
                None,
                false,
                &[("n", links.len().to_string()), ("cli", cli.into())],
            ));
        }
        Ok(None) | Err(_) => return Ok(item("skills", None, "config_ilegivel", None, false, &[])),
        _ => {}
    }
    Ok(item(
        "skills",
        Some(true),
        "skills_ok",
        None,
        false,
        &[("n", links.len().to_string()), ("origem", origin(env, repo, &links)?)],
    ))
}
/// Quantos links vêm de cada fonte, no texto do card ("3 pessoais, 2 hangar").
fn origin(env: &AccountEnvironment, repo: &Path, links: &[std::path::PathBuf]) -> Result<String, String> {
    let mut counts = [0usize; 4];
    let roots = [
        ("plugins", env.home.join(".claude/plugins")),
        ("pessoais", env.home.join(".claude/skills")),
        ("hangar", repo.join("skills")),
        ("agents", env.home.join(".agents/skills")),
    ];
    for link in links {
        let target = std::fs::read_link(link).map_err(|e| e.to_string())?;
        for (index, (_, root)) in roots.iter().enumerate() {
            if target.starts_with(root) && target != *root {
                counts[index] += 1;
                break;
            }
        }
    }
    Ok(roots
        .iter()
        .enumerate()
        .filter(|(i, _)| counts[*i] > 0)
        .map(|(i, (name, _))| format!("{} {name}", counts[i]))
        .collect::<Vec<_>>()
        .join(", "))
}
/// Só os links nossos contam: o que a pessoa pôs na pasta do `agy` não é ponte nem conserto.
pub fn agy_skills(env: &AccountEnvironment, repo: &Path) -> Value {
    let bridge = super::skills::agy_bridge(&env.home);
    let links = match super::skills::managed_links(&bridge, &super::skills::roots(env, repo)) {
        Ok(links) => links,
        Err(_) => return item("skills", None, "config_ilegivel", None, false, &[]),
    };
    if links.is_empty() {
        return item("skills", Some(false), "agy_skills_desligadas", Some("skills-agy"), false, &[]);
    }
    let dead = links.iter().filter(|p| !p.exists()).count();
    if dead > 0 {
        return item(
            "skills",
            Some(false),
            "links_pendurados",
            Some("skills-agy"),
            false,
            &[("n", dead.to_string()), ("total", links.len().to_string())],
        );
    }
    match origin(env, repo, &links) {
        Ok(text) => item("skills", Some(true), "skills_ok", None, false, &[("n", links.len().to_string()), ("origem", text)]),
        Err(_) => item("skills", None, "config_ilegivel", None, false, &[]),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::harness_setup::skills;

    fn skill(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\n").unwrap();
    }

    fn setup() -> (tempfile::TempDir, AccountEnvironment, std::path::PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let env = AccountEnvironment::from_pairs([("HOME", home.path().to_string_lossy().to_string()), ("PATH", String::new())]);
        let repo = home.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        skill(&home.path().join(".claude/skills/foo"));
        skill(&home.path().join(".claude/skills/bar"));
        (home, env, repo)
    }

    #[test]
    fn the_agy_skills_are_off_until_the_repair_links_them() {
        let (home, env, repo) = setup();
        let value = agy_skills(&env, &repo);
        assert_eq!(value["ok"], false);
        assert_eq!(value["codigo"], "agy_skills_desligadas");
        assert_eq!(value["conserto"], "skills-agy");
        // Uma skill da própria pessoa na pasta não liga a ponte.
        let folder = home.path().join(".gemini/antigravity-cli/skills");
        skill(&folder.join("bar"));
        assert_eq!(agy_skills(&env, &repo)["codigo"], "agy_skills_desligadas");
        skills::rebuild_agy(&env, &repo).unwrap();
        let value = agy_skills(&env, &repo);
        assert_eq!(value["ok"], true);
        assert_eq!(value["codigo"], "skills_ok");
        assert_eq!(value["params"]["n"], "1");
        assert_eq!(value["params"]["origem"], "1 pessoais");
        assert!(folder.join("foo").is_symlink());
        assert!(!folder.join("bar").is_symlink() && folder.join("bar/SKILL.md").is_file(), "a pessoal fica");
    }

    #[test]
    fn a_dangling_agy_link_asks_for_the_repair() {
        let (home, env, repo) = setup();
        skills::rebuild_agy(&env, &repo).unwrap();
        std::fs::remove_dir_all(home.path().join(".claude/skills/foo")).unwrap();
        let value = agy_skills(&env, &repo);
        assert_eq!(value["codigo"], "links_pendurados");
        assert_eq!(value["params"]["n"], "1");
        assert_eq!(value["params"]["total"], "2");
        assert_eq!(value["conserto"], "skills-agy");
    }

    #[test]
    fn the_startup_rebuild_never_creates_the_agy_folder() {
        let (home, env, repo) = setup();
        let report = skills::rebuild_report(&env, &repo, false);
        assert!(report.stats.get("antigravity").is_none());
        assert!(!home.path().join(".gemini/antigravity-cli/skills").exists());
        assert!(!home.path().join(".gemini").exists());
        // Com a pasta já criada, a mesma rodada a mantém em dia.
        std::fs::create_dir_all(home.path().join(".gemini/antigravity-cli/skills")).unwrap();
        let report = skills::rebuild_report(&env, &repo, false);
        assert!(report.errors.is_empty());
        assert_eq!(report.stats["antigravity"]["criados"], 2);
        assert!(home.path().join(".gemini/antigravity-cli/skills/foo").is_symlink());
    }
}
