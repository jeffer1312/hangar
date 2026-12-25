use super::{
    apply::Apply,
    bundle::Bundle,
    export::Context,
    files,
    paths::{self, Roots},
};
use serde_json::json;
fn roots(home: &std::path::Path) -> Roots {
    Roots {
        home: home.display().to_string(),
        claude: home.join(".claude").display().to_string(),
        codex: home.join(".codex").display().to_string(),
        hangar: home.join("checkout").display().to_string(),
    }
}
#[test]
fn shared_preferences_copy_worktree_settings_to_the_destination() {
    use hangar_workspace::worktree_settings::{KeepWhen, WorktreeSettings};
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let source_home = source.path().join("worktree-home");
    let target_home = target.path().join("worktree-home");
    let settings = WorktreeSettings {
        location: source_home.join("trees").to_string_lossy().into_owned(),
        inactive_days: Some(5),
        delete_merged: true,
        delete_unchanged: true,
        keep_when: KeepWhen::UncommittedChanges,
    };
    settings
        .save_at(
            &source_home.join(".hangar/worktree-settings.json"),
            &source_home,
        )
        .unwrap();
    let mut context = Context::new(roots(&source.path().join("account-home")));
    context.worktree_home = source_home;
    let bundle = super::export::export(&context, &["hangar_prefs".into()], None, true).unwrap();
    assert!(bundle.manifest()["items"]["hangar_prefs"]["hashes"]["worktrees"].is_string());
    let bundle = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    let mut target_context = Context::new(roots(&target.path().join("account-home")));
    target_context.worktree_home = target_home.clone();
    let previous = WorktreeSettings {
        inactive_days: Some(30),
        ..Default::default()
    };
    let target_file = target_home.join(".hangar/worktree-settings.json");
    previous.save_at(&target_file, &target_home).unwrap();
    let mut apply = Apply::new(
        target_context.clone(),
        bundle,
        "worktrees",
        Default::default(),
    );
    apply.apply_item("hangar_prefs").unwrap();
    let copied = WorktreeSettings::load_at(&target_file).unwrap();
    assert_eq!(copied.inactive_days, Some(5));
    assert!(copied.delete_merged);
    assert!(copied.delete_unchanged);
    assert_eq!(copied.keep_when, KeepWhen::UncommittedChanges);
    assert_eq!(
        copied.location_path(&target_home).unwrap(),
        target_home.join("trees"),
    );
    assert!(
        !target
            .path()
            .join("account-home/.hangar/worktree-settings.json")
            .exists()
    );
    assert!(
        apply.report["hangar_prefs"]["changed"]
            .as_array()
            .unwrap()
            .contains(&json!("worktrees"))
    );
    assert_eq!(
        WorktreeSettings::load_at(&apply.backups.join("files/.hangar/worktree-settings.json"))
            .unwrap(),
        previous
    );
    let selected = json!({"hangar_prefs": ["dictation_organization_mode"]});
    let filtered = super::export::export(
        &context,
        &["hangar_prefs".into()],
        selected.as_object(),
        true,
    )
    .unwrap();
    assert!(filtered.items["hangar_prefs"].get("worktrees").is_none());
    let mut filtered_apply = Apply::new(target_context, filtered, "filtered", Default::default());
    filtered_apply.apply_item("hangar_prefs").unwrap();
    assert_eq!(WorktreeSettings::load_at(&target_file).unwrap(), copied);
}
#[test]
fn default_worktree_settings_are_exported_and_a_rejected_copy_only_warns() {
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let mut context = Context::new(roots(&source.path().join("account-home")));
    context.worktree_home = source.path().join("worktree-home");
    let mut bundle = super::export::export(&context, &["hangar_prefs".into()], None, true).unwrap();
    assert!(bundle.items["hangar_prefs"]["hashes"]["worktrees"].is_string());
    bundle.items["hangar_prefs"]["worktrees"]["future_field"] = json!(true);
    let mut target_context = Context::new(roots(&target.path().join("account-home")));
    target_context.worktree_home = target.path().join("worktree-home");
    let mut apply = Apply::new(target_context, bundle, "rejected", Default::default());
    apply.apply_item("hangar_prefs").unwrap();
    assert!(
        !target
            .path()
            .join("worktree-home/.hangar/worktree-settings.json")
            .exists()
    );
    let report = apply.report["hangar_prefs"].to_string();
    assert!(
        report.contains("config_sync_pref_rejected") && report.contains("worktrees"),
        "{report}"
    );
}
#[test]
fn shared_preferences_copy_placement_rules_to_the_destination() {
    use hangar_placement::{Limits, PlacementConfig, UiMode, store};
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let source_home = source.path().join("account-home");
    let target_home = target.path().join("account-home");
    let rules = PlacementConfig {
        ui_mode: UiMode::Ask,
        limits: Limits {
            mem_free_pct: 25,
            working: 3,
            open: 7,
            cpu_pct: 90,
        },
        // Pasta de outra máquina: vai como está, sem virar caminho do destino.
        clone_dirs: [(
            "vm".to_owned(),
            source_home.join("Projetos").to_string_lossy().into_owned(),
        )]
        .into(),
        ..Default::default()
    };
    store::save(&source_home, &rules).unwrap();
    let bundle = super::export::export(
        &Context::new(roots(&source_home)),
        &["hangar_prefs".into()],
        None,
        true,
    )
    .unwrap();
    assert!(bundle.manifest()["items"]["hangar_prefs"]["hashes"]["placement"].is_string());
    let bundle = Bundle::unpack(&bundle.pack().unwrap()).unwrap();
    std::fs::create_dir_all(store::path(&target_home).parent().unwrap()).unwrap();
    std::fs::write(store::path(&target_home), b"{quebrado").unwrap();
    let mut apply = Apply::new(
        Context::new(roots(&target_home)),
        bundle,
        "placement",
        Default::default(),
    );
    apply.apply_item("hangar_prefs").unwrap();
    assert_eq!(store::load(&target_home).unwrap(), rules);
    assert!(
        apply.report["hangar_prefs"]["changed"]
            .as_array()
            .unwrap()
            .contains(&json!("placement"))
    );
    assert_eq!(
        std::fs::read(apply.backups.join("files/.hangar/placement.json")).unwrap(),
        b"{quebrado"
    );
}
#[test]
fn a_rejected_placement_copy_only_warns() {
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let mut bundle = super::export::export(
        &Context::new(roots(source.path())),
        &["hangar_prefs".into()],
        None,
        true,
    )
    .unwrap();
    bundle.items["hangar_prefs"]["placement"]["schedule_rules"] =
        json!([{"from": "09:00", "to": "18:00", "tz": "Lua/Base", "avoid": "nb"}]);
    let mut apply = Apply::new(
        Context::new(roots(target.path())),
        bundle,
        "rejected",
        Default::default(),
    );
    apply.apply_item("hangar_prefs").unwrap();
    assert!(!hangar_placement::store::path(target.path()).exists());
    let report = apply.report["hangar_prefs"].to_string();
    assert!(
        report.contains("config_sync_pref_rejected") && report.contains("schedule_rules[0].tz"),
        "{report}"
    );
}

#[tokio::test]
async fn json_application_and_model_restore_share_the_lock() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".claude");
    std::fs::create_dir_all(&config).unwrap();
    let path = config.join("settings.json");
    std::fs::write(&path, br#"{"model":"temporary"}"#).unwrap();
    let backup = home.path().join("backups");
    let before = hangar_session_base::model_picker::default_model::Snapshot::Model(json!("original"));
    let guard = hangar_core::config_lock::lock_config(&path).unwrap();
    let edit = || {
        files::edit_json(&path, &backup, |data| {
            data["kept"] = json!(true);
            Ok(())
        })
    };
    assert_eq!(edit().unwrap_err().code, "config_sync_changed");
    assert!(
        hangar_session_base::model_picker::default_model::restore_after_write(&config, &before)
            .await
            .is_err()
    );
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(data["model"], "temporary");
    assert!(data.get("kept").is_none());
    drop(guard);
    assert!(edit().unwrap());
    assert!(
        hangar_session_base::model_picker::default_model::restore_after_write(&config, &before)
            .await
            .unwrap()
    );
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(data["model"], "original");
    assert_eq!(data["kept"], true);
}

#[test]
fn jev_reads_after_the_participating_writer_releases_its_lock() {
    use hangar_accounts_service::accounts::environment::AccountEnvironment;
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".claude.json");
    std::fs::write(&path, br#"{"mcpServers":{"hangar-computer-control":{"command":"tool","env":{"LOCAL":"original"}}}}"#).unwrap();
    let env = AccountEnvironment::from_map(
        [
            ("HOME".into(), home.path().display().to_string()),
            ("USERPROFILE".into(), home.path().display().to_string()),
            ("TYPESAFE_API_KEY".into(), "fixture-key".into()),
        ]
        .into(),
    );
    let config = super::runtime::RuntimeConfig::new(env).unwrap();
    std::fs::create_dir_all(config.path.parent().unwrap()).unwrap();
    std::fs::write(&config.path, br#"{"jev_api_key":"fixture-key"}"#).unwrap();
    let guard = hangar_core::config_lock::lock_config(&path).unwrap();
    assert!(config.sync_jev().is_err());
    let unchanged: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        unchanged["mcpServers"]["hangar-computer-control"]["env"]["LOCAL"],
        "original"
    );
    std::fs::write(&path, br#"{"kept":true,"mcpServers":{"other":{"command":"keep"},"hangar-computer-control":{"command":"tool","env":{"LOCAL":"changed"}}}}"#).unwrap();
    drop(guard);
    config.sync_jev().unwrap();
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(data["kept"], true);
    assert_eq!(data["mcpServers"]["other"]["command"], "keep");
    assert_eq!(
        data["mcpServers"]["hangar-computer-control"]["env"]["LOCAL"],
        "changed"
    );
    assert_eq!(
        data["mcpServers"]["hangar-computer-control"]["env"]["TYPESAFE_API_KEY"],
        "fixture-key"
    );
}

#[test]
fn failed_skill_listing_is_excluded_instead_of_exported_empty() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    std::fs::create_dir_all(&context.roots.claude).unwrap();
    std::fs::write(
        std::path::Path::new(&context.roots.claude).join("skills"),
        b"not a directory",
    )
    .unwrap();
    let bundle = super::export::export(&context, &["claude_skills".into()], None, false).unwrap();
    assert!(!bundle.items.contains_key("claude_skills"));
    assert_eq!(
        bundle.warnings["claude_skills"][0]["code"],
        "config_sync_item_failed"
    );
}

#[test]
fn shared_account_application_keeps_login_and_reserved_settings() {
    use hangar_accounts_service::accounts::{Provider, aliases, catalog, storage};
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    let mut bundle = Bundle::default();
    bundle.items.insert("claude_accounts".into(), json!({"accounts":{"example":{
        "alias":"  Exemplo  ","settings":{"model":"incoming","env":{"REMOTE":"ignored"},"permissions":{"allow":["unexpected"]}}
    }}}));
    let mut apply = Apply::new(context, bundle, "accounts", Default::default());
    let account = apply.services.accounts.target(Provider::Claude, "example");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::write(account.join(storage::CLAUDE_MARKER), b"managed").unwrap();
    std::fs::write(
        account.join("settings.json"),
        br#"{"model":"local","env":{"LOCAL":"kept"},"permissions":{"allow":["known"]}}"#,
    )
    .unwrap();
    std::fs::write(account.join(".credentials.json"), b"fixture-login").unwrap();
    std::fs::write(account.join(".claude.json"), b"fixture-local-state").unwrap();
    apply.apply_item("claude_accounts").unwrap();
    let settings = super::export::read_json(&account.join("settings.json")).unwrap();
    assert_eq!(settings["model"], "incoming");
    assert_eq!(settings["env"]["LOCAL"], "kept");
    assert!(settings["env"].get("REMOTE").is_none());
    assert_eq!(settings["permissions"]["allow"], json!(["known"]));
    assert_eq!(
        std::fs::read(account.join(".credentials.json")).unwrap(),
        b"fixture-login"
    );
    assert_eq!(
        std::fs::read(account.join(".claude.json")).unwrap(),
        b"fixture-local-state"
    );
    let id = format!("claude:{}", catalog::resolved(&account).display());
    assert_eq!(aliases::read(&apply.services.accounts.env)[&id], "Exemplo");
    assert!(
        apply.report["claude_accounts"]["changed"]
            .as_array()
            .unwrap()
            .contains(&json!("example"))
    );
}

#[test]
fn shared_preferences_use_runtime_validation_and_preserve_local_choices() {
    let home = tempfile::tempdir().unwrap();
    let context = Context::new(roots(home.path()));
    std::fs::create_dir_all(context.preferences.parent().unwrap()).unwrap();
    let original =
        br#"{"notify_finished":true,"dictation_max_minutes":10,"sync":false,"scan_roots":"local"}"#;
    std::fs::write(&context.preferences, original).unwrap();
    let mut bundle = Bundle::default();
    bundle.items.insert(
        "hangar_prefs".into(),
        json!({"prefs":{
            "notify_finished":false,"dictation_max_minutes":31,"sync":true,"scan_roots":"remote"
        }}),
    );
    let mut apply = Apply::new(context.clone(), bundle, "preferences", Default::default());
    apply.apply_item("hangar_prefs").unwrap();
    let preferences = super::export::read_json(&context.preferences).unwrap();
    assert_eq!(preferences["notify_finished"], false);
    assert_eq!(preferences["dictation_max_minutes"], 10);
    assert_eq!(preferences["sync"], false);
    assert_eq!(preferences["scan_roots"], "local");
    let warnings = apply.report["hangar_prefs"]["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning["code"] == "config_sync_pref_rejected"
                && warning["params"]["key"] == "dictation_max_minutes")
    );
    assert_eq!(
        std::fs::read(apply.backups.join("files/.claude/runtime-config.json")).unwrap(),
        original
    );
}
