//! Conta adicional por atalho: o que passa a ser da padrão, o que continua da conta e a volta para a cópia.
#![cfg(unix)]
mod common;

use common::{Fixture, has};
use futures_util::future::BoxFuture;
use hangar_codex_account_sync::{
    ConfigPlan, Native, Paths,
    links::{self, Step},
    state_file,
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::symlink, path::Path};

/// Só o que os atalhos usam: ler TOML e gravar no `config.toml` da padrão.
struct Cli;
impl Native for Cli {
    fn parse_toml(&self, raw: &str) -> Result<Value, String> {
        toml::from_str(raw).map_err(|error| error.to_string())
    }
    fn edit_config<'a>(&'a mut self, path: &'a Path, _: &'a Path, _: &'a Path, plan: &'a mut ConfigPlan<'_>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let raw = fs::read_to_string(path).unwrap_or_default();
            let mut value = self.parse_toml(&raw)?;
            let edits = plan(&value)?;
            if edits.is_empty() { return Ok(()); }
            for edit in edits {
                let keys: Vec<String> = serde_json::from_str(&format!("[{}]", edit["keyPath"].as_str().unwrap().replace("\".\"", "\",\""))).unwrap();
                let slot = keys.iter().fold(&mut value, |slot, key| &mut slot[key.as_str()]);
                *slot = edit["value"].clone();
            }
            fs::write(path, toml::to_string(&value).unwrap()).map_err(|error| error.to_string())
        })
    }
    fn sync_plugins<'a>(&'a mut self, _: Paths<'a>, _: &'a Value) -> BoxFuture<'a, Result<Value, String>> {
        unreachable!("a conta por atalho não copia plugins")
    }
    fn check_trust(&mut self) -> BoxFuture<'_, Result<Option<bool>, String>> {
        unreachable!("a aprovação dos hooks é de quem chama")
    }
    fn cli_version(&mut self, _: bool) -> BoxFuture<'_, Result<String, String>> {
        unreachable!("os atalhos não dependem da versão")
    }
    fn now(&self) -> f64 { 0.0 }
}

fn default_account() -> Fixture {
    let f = Fixture::new();
    f.source("config.toml", "model = 'm'\n[marketplaces.team]\nsource_type = 'git'\n");
    f.source("hooks.json", "{}");
    f.source("hooks/run.sh", "exit 0\n");
    f.source("skills/review/SKILL.md", "review");
    f.source("skills/.system/SKILL.md", "do Codex");
    f.source("plugins/cache/team/p/1/plugin.json", "{}");
    f.source("plugins/cache/openai-curated-remote/r/1/plugin.json", "{}");
    f
}

/// O estado que a herança por cópia deixa: a conta já tem coisas trazidas da padrão.
fn copied(f: &Fixture, resources: Value) {
    let state = state_file(f.directory.path(), &f.destination).unwrap();
    let state = state.unwrap_or_else(|| panic!("a conta existe"));
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(state, json!({"public":{"status":"ready"},"resources":resources}).to_string()).unwrap();
}

fn links_to_default(f: &Fixture, name: &str) -> bool {
    fs::read_link(f.destination.join(name)).is_ok_and(|target| target == f.source.join(name))
}

fn read(path: &Path) -> String { fs::read_to_string(path).unwrap() }

#[tokio::test]
async fn new_account_uses_the_default_and_keeps_its_own_login_and_remote_plugins() {
    let f = default_account();
    f.target("auth.json", "login");
    f.target("sessions/a.jsonl", "conversa");
    f.target("plugins/cache/openai-curated-remote/mine/1/plugin.json", "{}");
    assert_eq!(links::next(f.paths(), &Cli), Step::Link);
    let result = links::link(f.paths(), &mut Cli).await;
    assert_eq!((&result["status"], &result["linked"]), (&json!("ready"), &json!(true)), "{result}");
    assert!(links::active(&f.destination));
    for name in ["config.toml", "hooks.json", "hooks", "skills/review", "plugins/cache/team", ".tmp/marketplaces"] {
        assert!(links_to_default(&f, name), "{name}");
    }
    assert!(!f.destination.join("skills/.system").exists());
    assert!(f.destination.join("plugins/cache/openai-curated-remote/mine").is_dir());
    assert!(!f.destination.join("plugins/cache/openai-curated-remote/r").exists());
    assert_eq!((read(&f.destination.join("auth.json")), read(&f.destination.join("sessions/a.jsonl"))), ("login".into(), "conversa".into()));
    assert!(!f.source.join("auth.json").exists());
    assert_eq!(f.config("config.toml")["cli_auth_credentials_store"], "file");
}

#[tokio::test]
async fn copied_account_keeps_what_it_had_and_its_personal_skill() {
    let f = default_account();
    f.target("config.toml", "model = 'antigo'\n[projects.'/w/mine']\ntrust_level = 'trusted'\n[projects.'/w/no']\ntrust_level = 'untrusted'\n");
    f.target("skills/review/SKILL.md", "cópia");
    f.target("skills/gone/SKILL.md", "saiu da padrão");
    f.target("skills/personal/SKILL.md", "só desta conta");
    copied(&f, json!({"skills/review/SKILL.md":{},"skills/gone/SKILL.md":{}}));
    assert_eq!(links::next(f.paths(), &Cli), Step::Convert);
    links::link(f.paths(), &mut Cli).await;
    let kept = f.destination.join(".hangar-before-links/1");
    assert!(read(&kept.join("config.toml")).contains("antigo"));
    assert_eq!(read(&kept.join("skills/review/SKILL.md")), "cópia");
    assert_eq!(read(&kept.join("skills/gone/SKILL.md")), "saiu da padrão");
    assert!(!f.destination.join("skills/gone").exists());
    assert_eq!(read(&f.destination.join("skills/personal/SKILL.md")), "só desta conta");
    let config = f.config("config.toml");
    assert_eq!((&config["model"], &config["projects"]["/w/mine"]["trust_level"]), (&json!("m"), &json!("trusted")));
    assert!(config["projects"].get("/w/no").is_none());
}

#[tokio::test]
async fn repeating_changes_nothing_and_follows_the_default() {
    let f = default_account();
    links::link(f.paths(), &mut Cli).await;
    let config = read(&f.source.join("config.toml"));
    assert_eq!(links::next(f.paths(), &Cli), Step::Link);
    links::link(f.paths(), &mut Cli).await;
    assert_eq!(read(&f.source.join("config.toml")), config);
    assert!(!f.destination.join(".hangar-before-links").exists());
    fs::remove_dir_all(f.source.join("skills/review")).unwrap();
    f.source("skills/new/SKILL.md", "nova");
    links::link(f.paths(), &mut Cli).await;
    assert!(fs::symlink_metadata(f.destination.join("skills/review")).is_err());
    assert!(links_to_default(&f, "skills/new"));
}

#[tokio::test]
async fn interrupted_conversion_is_finished_and_never_overwrites_what_was_kept() {
    let f = default_account();
    f.target(".hangar-linked-v1", "");
    f.target(".hangar-before-links/1/hooks.json", "guardado antes da queda");
    f.target("hooks.json", "de agora");
    symlink(f.source.join("config.toml"), f.destination.join("config.toml")).unwrap();
    assert_eq!(links::next(f.paths(), &Cli), Step::Link);
    links::link(f.paths(), &mut Cli).await;
    assert!(links_to_default(&f, "hooks.json"));
    assert_eq!(read(&f.destination.join(".hangar-before-links/1/hooks.json")), "guardado antes da queda");
    assert_eq!(read(&f.destination.join(".hangar-before-links/2/hooks.json")), "de agora");
}

#[tokio::test]
async fn catalog_added_by_the_account_moves_to_the_default() {
    let f = default_account();
    f.source("config.toml", "[marketplaces.team]\n[marketplaces.added]\n");
    f.target("plugins/cache/added/p/1/plugin.json", "{}");
    f.target("plugins/cache/unknown/p/1/plugin.json", "{}");
    links::link(f.paths(), &mut Cli).await;
    assert!(f.source.join("plugins/cache/added/p/1/plugin.json").is_file());
    assert!(links_to_default(&f, "plugins/cache/added"));
    assert!(!f.source.join("plugins/cache/unknown").exists());
    assert!(f.destination.join("plugins/cache/unknown/p/1/plugin.json").is_file());
}

#[tokio::test]
async fn identity_keys_on_either_side_keep_the_copy() {
    for (key, config) in [
        ("cli_auth_credentials_store", "cli_auth_credentials_store = 'keyring'\n"),
        ("model_provider", "model_provider = 'other'\n"),
        ("model_provider", "[profiles.p]\nmodel_provider = 'other'\n"),
        ("forced_login_method", "forced_login_method = 'api'\n"),
        ("forced_chatgpt_workspace_id", "forced_chatgpt_workspace_id = 'w'\n"),
        ("sqlite_home", "sqlite_home = '/x'\n"),
    ] {
        let f = default_account();
        f.source("config.toml", config);
        assert_eq!(links::next(f.paths(), &Cli), Step::Copy, "{config}");
        f.target(".hangar-linked-v1", "");
        assert_eq!(links::next(f.paths(), &Cli), Step::Undo(key), "{config}");
        let f = default_account();
        f.target("config.toml", config);
        assert_eq!(links::next(f.paths(), &Cli), Step::Copy, "{config}");
    }
}

#[tokio::test]
async fn unreadable_default_never_removes_the_account_links() {
    let f = default_account();
    links::link(f.paths(), &mut Cli).await;
    f.source("config.toml", "não é toml [");
    assert_eq!(links::next(f.paths(), &Cli), Step::Link);
    let result = links::link(f.paths(), &mut Cli).await;
    assert_eq!(result["status"], "error");
    assert!(has(&result, "codex_account_prepare_failed"));
    for name in ["config.toml", "skills/review", "plugins/cache/team"] { assert!(links_to_default(&f, name), "{name}"); }
}

#[tokio::test]
async fn undo_leaves_the_account_ready_for_the_copy_and_the_default_untouched() {
    let f = default_account();
    f.target("skills/personal/SKILL.md", "só desta conta");
    links::link(f.paths(), &mut Cli).await;
    assert!(links::undo(f.paths()).await.is_none());
    assert!(!links::active(&f.destination));
    for name in ["hooks.json", "hooks", "skills/review", "plugins/cache/team"] {
        assert!(fs::symlink_metadata(f.destination.join(name)).is_err(), "{name}");
        assert!(f.source.join(name).exists(), "{name}");
    }
    assert!(!f.destination.join("config.toml").is_symlink());
    assert!(f.destination.join("skills/personal/SKILL.md").is_file());
}
