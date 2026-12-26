//! Contrato compartilhado de leitura e escrita do arquivo de configuração.
#[test]
fn captured_environment_and_user_file_follow_settings_precedence() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let backend = temp.path().join("backend");
    std::fs::create_dir_all(&backend).unwrap();
    let environment = [("CHANNEL".to_owned(), "environment".to_owned())].into();
    std::fs::write(
        backend.join(".env"),
        "CHANNEL=file\ncp_server_id=${CHANNEL}\n",
    )
    .unwrap();
    let read = |environment: &std::collections::BTreeMap<String, String>| {
        hangar_server::machine_peers::config_value_with_settings_environment(
            &home,
            Some(&backend),
            "CP_SERVER_ID",
            &hangar_server::machine_peers::dotenv::SettingsEnvironment::from_pairs(environment.clone()),
        )
    };
    assert_eq!(read(&environment).unwrap().as_deref(), Some("file"));
    std::fs::write(backend.join(".env"), "CP_SERVER_ID=${CHANNEL}\n").unwrap();
    assert_eq!(read(&environment).unwrap().as_deref(), Some("environment"));
    let mut override_env = environment.clone();
    override_env.insert("CP_SERVER_ID".into(), "override".into());
    assert_eq!(read(&override_env).unwrap().as_deref(), Some("override"));
    std::fs::remove_file(backend.join(".env")).unwrap();
    assert_eq!(read(&environment).unwrap(), None);
    std::fs::create_dir(backend.join(".env")).unwrap();
    assert!(read(&environment).is_err());
}
proptest::proptest! {
    #[test]
    fn arbitrary_dotenv_is_deterministic_and_an_explicit_override_wins(raw in ".{0,1000}") {
        use hangar_server::machine_peers::dotenv::{SettingsEnvironment,file_settings};
        let env=[("CP_SERVER_ID".to_owned(),"override".to_owned())].into();
        let first=file_settings(&raw,&env);
        proptest::prop_assert_eq!(first,file_settings(&raw,&env));
        let actual = SettingsEnvironment::from_pairs(env).value(&raw,"CP_SERVER_ID").unwrap();
        proptest::prop_assert_eq!(actual.as_deref(),Some("override"));
    }
}
#[cfg(unix)]
#[test]
#[ignore = "auxiliar de ambiente inválido, chamado em processo isolado"]
fn invalid_environment_helper() {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let result = hangar_server::machine_peers::config_value_with_settings_environment(
        &home, None, "CP_SERVER_ID", &hangar_server::machine_peers::dotenv::SettingsEnvironment::capture());
    assert!(
        result.is_err(),
        "a chave relevante fora de UTF-8 deve ser recusada sem distinção de caixa"
    );
}
#[cfg(unix)]
#[test]
fn invalid_environment_value_is_rejected_for_every_key_case() {
    use std::os::unix::ffi::OsStringExt;
    for key in ["CP_SERVER_ID", "cp_server_id", "Cp_Server_Id"] {
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "dotenv_config::invalid_environment_helper",
                "--ignored",
                "--nocapture",
            ])
            .env_clear()
            .env("HOME", home.path())
            .env(key, std::ffi::OsString::from_vec(vec![0xff]))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{key}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
}

#[test]
fn settings_environment_preserves_original_case_collision_order() {
    for (pairs, expected) in [
        (vec![("CP_SERVER_ID", "upper"), ("cp_server_id", "lower")], "lower"),
        (vec![("cp_server_id", "lower"), ("CP_SERVER_ID", "upper")], "upper"),
    ] {
        let environment = hangar_server::machine_peers::dotenv::SettingsEnvironment::from_pairs(pairs);
        let raw = "CP_PUBLIC_URL=${CP_SERVER_ID}\n";
        assert_eq!(environment.value(raw, "CP_SERVER_ID").unwrap().as_deref(), Some(expected));
        assert_eq!(environment.value(raw, "CP_PUBLIC_URL").unwrap().as_deref(), Some("upper"));
    }
}

#[test]
fn account_environment_preserves_order_with_current_values_and_new_keys() {
    use hangar_server::{accounts::environment::AccountEnvironment,machine_peers::dotenv::SettingsEnvironment};
    let mut environment=AccountEnvironment::from_pairs([("cp_server_id","lower"),("CP_SERVER_ID","upper"),("REMOVE","old"),("HANGAR_AUTH_CONTEXT","private")]);
    environment.base.insert("cp_server_id".into(),"changed".into());
    environment.base.remove("REMOVE");
    environment.base.insert("NEW".into(),"added".into());
    environment.base.insert("HANGAR_AUTH_CONTEXT".into(),"private-again".into());
    let pairs=environment.ordered_pairs();
    assert_eq!(pairs,vec![("cp_server_id".into(),"changed".into()),("CP_SERVER_ID".into(),"upper".into()),("NEW".into(),"added".into())]);
    assert_eq!(SettingsEnvironment::from_pairs(pairs).value("","CP_SERVER_ID").unwrap().as_deref(),Some("upper"));
    let from_map=AccountEnvironment::from_map(std::collections::BTreeMap::from([("Z".into(),"z".into()),("A".into(),"a".into())]));
    assert_eq!(from_map.ordered_pairs(),vec![("A".into(),"a".into()),("Z".into(),"z".into())]);
}
