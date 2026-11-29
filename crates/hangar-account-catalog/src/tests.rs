use std::{fs, path::Path};

use serde_json::json;

use hangar_core::account_env::AccountEnvironment;

use crate::{AccountCatalog, CLAUDE_MARKER, CODEX_MARKER, PENDING, Provider};

fn environment(home: &Path) -> AccountEnvironment {
    let home = home.to_string_lossy().into_owned();
    AccountEnvironment::from_map(
        [("HOME".into(), home.clone()), ("USERPROFILE".into(), home)].into(),
    )
}

#[test]
fn missing_home_lists_no_extra_claude_account() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("missing").to_string_lossy().into_owned();
    let env = AccountEnvironment::from_map(
        [("HOME".into(), home.clone()), ("USERPROFILE".into(), home)].into(),
    );
    let service = AccountCatalog::new(&env);
    let rows = service.claude_catalog().unwrap();
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row["label"] != "missing"),
        "{rows}"
    );
}

/// Máquina que só tem o arquivo de apelidos do nome antigo (link de arquivo exige privilégio
/// no Windows) continua vendo o apelido.
#[test]
fn alias_falls_back_to_the_old_file_name() {
    let root = tempfile::tempdir().unwrap();
    let env = environment(root.path());
    let service = AccountCatalog::new(&env);
    let path = service.target(Provider::Claude, "work");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join(CLAUDE_MARKER), "").unwrap();
    let account = service.resolve(Provider::Claude, "work").unwrap();
    let id = format!("claude:{}", account.home.to_string_lossy());
    fs::create_dir_all(root.path().join(".claude")).unwrap();
    fs::write(
        root.path().join(".claude/.claude-pocket-apelidos.json"),
        json!({&id: "Antigo"}).to_string(),
    )
    .unwrap();
    let labels = || {
        service
            .claude_catalog()
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(labels().contains(&"Antigo".to_owned()), "{:?}", labels());
    fs::write(
        root.path().join(".claude/.hangar-apelidos.json"),
        json!({&id: "Novo"}).to_string(),
    )
    .unwrap();
    assert!(
        labels().contains(&"Novo".to_owned()),
        "o nome novo vence: {:?}",
        labels()
    );
}

#[test]
fn snapshots_only_publish_valid_managed_accounts_in_name_order() {
    let root = tempfile::tempdir().unwrap();
    let env = environment(root.path());
    let catalog = AccountCatalog::new(&env);
    for provider in [Provider::Claude, Provider::Codex] {
        for id in ["z", "a", "pending", "unmarked", "invalid"] {
            let path = catalog.target(provider, id);
            fs::create_dir(&path).unwrap();
            if id == "unmarked" {
                continue;
            }
            let marker = match provider {
                Provider::Claude => CLAUDE_MARKER,
                Provider::Codex => CODEX_MARKER,
            };
            let body = if provider == Provider::Codex {
                json!({"version":if id == "invalid" { 2 } else { 1 },"id":id}).to_string()
            } else {
                String::new()
            };
            fs::write(path.join(marker), body).unwrap();
            if id == "pending" {
                fs::write(path.join(PENDING), "").unwrap();
            }
        }
    }
    let names = |provider| {
        catalog
            .snapshot(provider)
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(Provider::Claude), ["a", "invalid", "z"]);
    assert_eq!(names(Provider::Codex), ["default", "a", "z"]);
    assert_eq!(
        catalog
            .resolve(Provider::Codex, "invalid")
            .unwrap_err()
            .code,
        "codex_account_invalid_marker"
    );
    for provider in [Provider::Claude, Provider::Codex] {
        assert!(catalog.resolve(provider, "pending").is_err());
        assert!(catalog.resolve(provider, "missing").is_err());
    }
}

#[test]
fn resolution_keeps_default_home_and_provider_error_contracts() {
    let root = tempfile::tempdir().unwrap();
    let mut env = environment(root.path());
    env.codex_default = root.path().join("configured");
    let catalog = AccountCatalog::new(&env);
    let default = catalog.resolve(Provider::Codex, "default").unwrap();
    assert_eq!(default.home, env.codex_default);
    assert!(default.is_default);
    assert_eq!(
        catalog
            .protect_delete(Provider::Codex, &default)
            .unwrap_err()
            .code,
        "codex_account_default_protected"
    );
    for name in ["", "Upper", "a/b", "name\n", "_name", "-name", "é"] {
        for (provider, code) in [
            (Provider::Claude, "erro_conta_nome_invalido"),
            (Provider::Codex, "codex_account_invalid_name"),
        ] {
            let error = catalog.resolve(provider, name).unwrap_err();
            assert_eq!((error.status, error.code), (400, code));
        }
    }
    for name in ["a", "0", "a-b_9", &"x".repeat(32)] {
        assert!(crate::valid_name(name), "{name}");
    }
    assert!(!crate::valid_name(&"x".repeat(33)));
    for (provider, code) in [
        (Provider::Claude, "erro_conta_inexistente"),
        (Provider::Codex, "codex_account_not_found"),
    ] {
        let error = catalog.resolve(provider, "missing").unwrap_err();
        assert_eq!((error.status, error.code), (404, code));
    }
}

#[test]
fn claude_fixed_catalog_keeps_labels_active_path_and_delete_protection() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(".claude-work");
    fs::create_dir(&path).unwrap();
    fs::write(path.join(CLAUDE_MARKER), "").unwrap();
    let mut env = environment(root.path());
    env.claude_base = path.clone();
    env.claude_fixed = format!("Rótulo:{},Repetida:{}", path.display(), path.display());
    let catalog = AccountCatalog::new(&env);
    let rows = catalog.claude_catalog().unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "caminho repetido precisa ser unificado");
    assert_eq!(
        rows[0]["path"],
        hangar_core::account_env::display_account_path(&path.canonicalize().unwrap())
    );
    assert_eq!(rows[0]["label"], "Rótulo");
    assert_eq!(rows[0]["active"], true);
    let account = catalog.resolve(Provider::Claude, "work").unwrap();
    assert_eq!(
        catalog
            .protect_delete(Provider::Claude, &account)
            .unwrap_err()
            .code,
        "erro_conta_ativa_backend"
    );
    env.claude_base = root.path().join(".claude");
    assert_eq!(
        AccountCatalog::new(&env)
            .protect_delete(Provider::Claude, &account)
            .unwrap_err()
            .code,
        "erro_conta_lista_fixa"
    );
}

#[cfg(unix)]
#[test]
fn linked_account_or_marker_does_not_become_managed() {
    let root = tempfile::tempdir().unwrap();
    let env = environment(root.path());
    let catalog = AccountCatalog::new(&env);
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("marker"), "").unwrap();
    for provider in [Provider::Claude, Provider::Codex] {
        let path = catalog.target(provider, "linked");
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(catalog.resolve(provider, "linked").is_err());
        let path = catalog.target(provider, "marker");
        fs::create_dir(&path).unwrap();
        let marker = if provider == Provider::Claude {
            CLAUDE_MARKER
        } else {
            CODEX_MARKER
        };
        std::os::unix::fs::symlink(outside.join("marker"), path.join(marker)).unwrap();
        assert!(!catalog.managed(provider, &path, "marker"));
    }
}

#[test]
fn missing_path_keeps_its_identity_after_birth_and_removal() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("revisão/nova");
    let before = crate::canonical_account_home(&path).unwrap();
    fs::create_dir_all(&path).unwrap();
    assert_eq!(crate::canonical_account_home(&path).unwrap(), before);
    fs::remove_dir_all(&path).unwrap();
    assert_eq!(crate::canonical_account_home(&path).unwrap(), before);
}

#[test]
fn windows_paths_keep_the_existing_normalization_fixture() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../backend/tests/fixtures/accounts_contract/account-keys.json"
    ))
    .unwrap();
    for row in fixture
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["windows"] == true)
    {
        let provider: Provider = serde_json::from_value(row["provider"].clone()).unwrap();
        assert_eq!(serde_json::to_value(provider).unwrap(), row["provider"]);
        for input in row["inputs"].as_array().unwrap() {
            assert_eq!(
                crate::normalize_windows_path(input.as_str().unwrap()),
                row["canonical"]
            );
        }
    }
}
