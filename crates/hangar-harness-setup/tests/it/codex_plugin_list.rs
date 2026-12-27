//! A reconciliação lê os plugins instalados por catálogo, sem a lista completa da CLI.
#![cfg(unix)]
use std::path::Path;

use hangar_accounts_service::accounts::environment::AccountEnvironment;
use hangar_harness_setup::codex_setup::{
    messages,
    native_cli::{AdminCli, Installed},
    phase::{Error, State},
    plugin_sync::{self, Actions, Paths},
};
use serde_json::{Value, json};

const NOW: f64 = 1_000_000.0;

/// A lista vem da CLI falsa; o resto da rodada não chama processo.
struct Listing { cli: AdminCli, detected: bool, upgraded: Vec<String>, added: Vec<String> }
impl Listing {
    fn new(cli: &AdminCli) -> Self { Self { cli: cli.clone(), detected: false, upgraded: Vec::new(), added: Vec::new() } }
}
fn native(message: String) -> Error { Error { kind: "CodexNativoErro", message } }
impl Actions for Listing {
    async fn installed(&mut self, marketplaces: &[String]) -> Result<Installed, Error> {
        self.cli.plugins_from(marketplaces, std::time::Duration::from_secs(60)).await.map_err(native)
    }
    async fn detect(&mut self) -> Result<Vec<Value>, Error> { self.detected = true; Ok(vec![]) }
    async fn import(&mut self, _: Vec<Value>) -> Result<Value, Error> { Ok(json!({})) }
    async fn upgrade(&mut self, name: &str) -> Result<Value, Error> { self.upgraded.push(name.into()); Ok(json!({})) }
    async fn add(&mut self, id: &str) -> Result<Value, Error> { self.added.push(id.into()); Err(native(format!("catálogo de {id} quebrado"))) }
    async fn hooks(&mut self, _: &Path) -> Result<(), Error> { Ok(()) }
    async fn edit(&mut self, _: Vec<(String, bool)>) -> Result<(), Error> { Ok(()) }
    fn checkpoint(&mut self, _: &mut Value, _: &State) -> Result<(), Error> { Ok(()) }
    fn now(&self) -> f64 { NOW }
}

struct Machine { root: tempfile::TempDir, cli: AdminCli }

/// `codex` falso: a lista sem filtro falha como a que passa do prazo, e o catálogo `broken` é recusado sozinho.
fn machine() -> Machine {
    let root = tempfile::tempdir().unwrap();
    let (home, codex, bin) = (root.path().join("home"), root.path().join("codex"), root.path().join("bin"));
    for dir in [&home.join(".claude/plugins"), &codex, &bin] { std::fs::create_dir_all(dir).unwrap(); }
    hangar_core::terminal_process::write_test_executable(&bin.join("codex"), r#"#!/bin/sh
printf '%s\n' "$5" >> "$FIXTURE_LOG"
case "$5" in
 --marketplace=good-codex) printf '{"installed":[{"pluginId":"kept@good-codex","version":"1"}],"available":[]}';;
 --marketplace=broken) echo 'failed to load configured marketplace snapshot(s)' >&2; exit 1;;
 *) exit 97;;
esac
"#);
    let log = root.path().join("log");
    let env = AccountEnvironment::from_pairs([
        ("HOME", home.to_string_lossy().into_owned()),
        ("PATH", bin.to_string_lossy().into_owned()),
        ("FIXTURE_LOG", log.to_string_lossy().into_owned()),
    ]);
    let cli = AdminCli::new(env, &home, &codex);
    Machine { root, cli }
}

#[tokio::test]
async fn plugins_are_read_per_marketplace_and_a_broken_one_does_not_stop_the_round() {
    let machine = machine();
    let (home, codex) = (machine.root.path().join("home"), machine.root.path().join("codex"));
    std::fs::write(home.join(".claude/settings.json"), json!({"enabledPlugins": {"kept@good": true, "lost@broken": true}}).to_string()).unwrap();
    std::fs::write(home.join(".claude/plugins/known_marketplaces.json"), json!({
        "good": {"source": {"source": "git", "url": "https://example.test/good.git"}},
        "broken": {"source": {"source": "git", "url": "https://example.test/broken.git"}},
    }).to_string()).unwrap();
    let market = |name: &str, repo: &str| format!("[marketplaces.{name}]\nsource_type = \"git\"\nsource = \"https://example.test/{repo}.git\"\n");
    std::fs::write(codex.join("config.toml"), market("good-codex", "good") + &market("broken", "broken") + &market("unrelated", "unrelated")).unwrap();
    let mut registry = json!({"marketplaces_em": NOW, "plugins": {
        "kept@good": {"path": home.to_string_lossy(), "versao": "1", "origem": "good-codex", "id_codex": "kept@good-codex"},
    }});
    let state = State::new(json!({"erros": [], "avisos": [], "progresso": null}));

    let backups = machine.root.path().join("backups");
    plugin_sync::run(&Paths { home: &home, codex: &codex, backups: &backups }, &mut registry, &state, false, &mut Listing::new(&machine.cli))
        .await
        .expect("a rodada segue sem a lista completa e sem o catálogo quebrado");

    assert!(registry["plugins"].get("kept@good").is_some());
    assert_eq!(registry["plugins_pendentes"], json!(["lost@broken"]));
    let errors: Vec<Value> = state.snapshot()["erros"].as_array().unwrap().iter().map(messages::serialize).collect();
    assert_eq!(errors.iter().map(|e| e["codigo"].as_str().unwrap()).collect::<Vec<_>>(), ["erro_plugin"]);
    let asked: std::collections::BTreeSet<String> =
        std::fs::read_to_string(machine.root.path().join("log")).unwrap().lines().map(str::to_owned).collect();
    assert_eq!(asked, ["--marketplace=broken", "--marketplace=good-codex"].map(str::to_owned).into());
    machine.cli.close().await.unwrap();
}

/// O catálogo recusado pode ter outro nome no Codex: o nome do registro vale até ele voltar a responder.
#[tokio::test]
async fn a_refused_marketplace_keeps_the_name_the_plugin_has_in_codex() {
    let machine = machine();
    let (home, codex) = (machine.root.path().join("home"), machine.root.path().join("codex"));
    std::fs::write(home.join(".claude/settings.json"), json!({"enabledPlugins": {"kept@good": true, "old@renamed": true}}).to_string()).unwrap();
    std::fs::write(home.join(".claude/plugins/known_marketplaces.json"), json!({
        "good": {"source": {"source": "git", "url": "https://example.test/good.git"}},
        "renamed": {"source": {"source": "git", "url": "https://example.test/broken.git"}},
    }).to_string()).unwrap();
    let market = |name: &str, repo: &str| format!("[marketplaces.{name}]\nsource_type = \"git\"\nsource = \"https://example.test/{repo}.git\"\n");
    std::fs::write(codex.join("config.toml"), market("good-codex", "good") + &market("broken", "broken")).unwrap();
    let entry = |id: &str| json!({"path": home.to_string_lossy(), "versao": "1", "origem": id.rsplit_once('@').unwrap().1, "id_codex": id});
    let mut registry = json!({"plugins": {"kept@good": entry("kept@good-codex"), "old@renamed": entry("old@broken")}});
    let state = State::new(json!({"erros": [], "avisos": [], "progresso": null}));

    let backups = machine.root.path().join("backups");
    let mut actions = Listing::new(&machine.cli);
    plugin_sync::run(&Paths { home: &home, codex: &codex, backups: &backups }, &mut registry, &state, true, &mut actions).await.unwrap();

    assert!(!actions.detected, "o plugin já instalado não volta para a importação");
    assert_eq!(actions.upgraded, ["broken", "good-codex"], "a atualização que conserta o catálogo usa o nome do Codex");
    assert_eq!(registry["plugins"]["old@renamed"]["id_codex"], "old@broken");
    machine.cli.close().await.unwrap();
}

/// Dois catálogos da mesma origem: o que respondeu diz o nome, e o do registro, recusado, não vira uma segunda identidade.
#[tokio::test]
async fn a_twin_marketplace_that_answers_wins_over_the_refused_name() {
    let machine = machine();
    let (home, codex) = (machine.root.path().join("home"), machine.root.path().join("codex"));
    std::fs::write(home.join(".claude/settings.json"), json!({"enabledPlugins": {"kept@good": true}}).to_string()).unwrap();
    std::fs::write(home.join(".claude/plugins/known_marketplaces.json"), json!({
        "good": {"source": {"source": "git", "url": "https://example.test/good.git"}},
    }).to_string()).unwrap();
    let market = |name: &str| format!("[marketplaces.{name}]\nsource_type = \"git\"\nsource = \"https://example.test/good.git\"\n");
    std::fs::write(codex.join("config.toml"), market("good-codex") + &market("broken")).unwrap();
    let mut registry = json!({"marketplaces_em": NOW, "plugins": {
        "kept@good": {"path": home.to_string_lossy(), "versao": "1", "origem": "broken", "id_codex": "kept@broken"},
    }});
    let state = State::new(json!({"erros": [], "avisos": [], "progresso": null}));

    let backups = machine.root.path().join("backups");
    let mut actions = Listing::new(&machine.cli);
    plugin_sync::run(&Paths { home: &home, codex: &codex, backups: &backups }, &mut registry, &state, false, &mut actions).await.unwrap();

    assert_eq!(actions.added, ["kept@good-codex"]);
    machine.cli.close().await.unwrap();
}

/// Com o mesmo nome nas duas CLIs não há dúvida de qual é: trocar para o gêmeo ligaria o plugin em dobro.
#[tokio::test]
async fn a_refused_marketplace_with_the_claude_name_is_not_replaced_by_its_twin() {
    let machine = machine();
    let (home, codex) = (machine.root.path().join("home"), machine.root.path().join("codex"));
    std::fs::write(home.join(".claude/settings.json"), json!({"enabledPlugins": {"kept@broken": true}}).to_string()).unwrap();
    std::fs::write(home.join(".claude/plugins/known_marketplaces.json"), json!({
        "broken": {"source": {"source": "git", "url": "https://example.test/good.git"}},
    }).to_string()).unwrap();
    let market = |name: &str| format!("[marketplaces.{name}]\nsource_type = \"git\"\nsource = \"https://example.test/good.git\"\n");
    std::fs::write(codex.join("config.toml"), market("good-codex") + &market("broken")).unwrap();
    let mut registry = json!({"plugins": {
        "kept@broken": {"path": home.to_string_lossy(), "versao": "1", "origem": "broken", "id_codex": "kept@broken"},
    }});
    let state = State::new(json!({"erros": [], "avisos": [], "progresso": null}));

    let backups = machine.root.path().join("backups");
    let mut actions = Listing::new(&machine.cli);
    plugin_sync::run(&Paths { home: &home, codex: &codex, backups: &backups }, &mut registry, &state, true, &mut actions).await.unwrap();

    assert_eq!((actions.upgraded, actions.added), (vec!["broken".to_owned()], vec!["kept@broken".to_owned()]));
    machine.cli.close().await.unwrap();
}

#[tokio::test]
async fn every_marketplace_refused_is_a_failure() {
    let machine = machine();
    let minute = std::time::Duration::from_secs(60);
    assert!(machine.cli.plugins_from(&["broken".into()], minute).await.is_err());
    assert!(machine.cli.plugins_from(&[], minute).await.unwrap().plugins.is_empty());
    machine.cli.close().await.unwrap();
}
