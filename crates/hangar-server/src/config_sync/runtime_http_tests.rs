//! O registro do que voltou ao padrão pelo que ficou no disco, com a rota de verdade.
use super::*;
use crate::{
    accounts::{AccountService, environment::AccountEnvironment},
    config::test_config,
};
use hangar_main_machine::{load_state, state_path};
use std::path::Path;

fn state(home: &Path) -> Arc<AppState> {
    // Sem uma instalação aqui, a busca acharia o `.env` da máquina que roda a prova.
    std::fs::create_dir_all(home.join(".hangar/current")).unwrap();
    let mut state = AppState::new(test_config("fixture-internal", "fixture-owner"));
    state.accounts = AccountService::new(AccountEnvironment::for_home(home));
    state.hangar_dir = home.join(".hangar");
    state.origins_home = home.to_path_buf();
    Arc::new(state)
}

async fn save(state: &Arc<AppState>, values: Value) -> StatusCode {
    let request = Request::builder()
        .method("POST")
        .uri("/api/config")
        .header("authorization", "Bearer fixture-owner")
        .body(axum::body::Body::from(values.to_string()))
        .unwrap();
    handle(State(state.clone()), ConnectInfo("127.0.0.1:0".parse().unwrap()), request).await.status()
}

#[tokio::test]
async fn a_reset_saved_before_the_failure_is_registered() {
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path());
    let preferences = home.path().join(".claude/runtime-config.json");
    std::fs::create_dir_all(preferences.parent().unwrap()).unwrap();
    std::fs::write(&preferences, json!({"notify_finished": false, "notify_dead": false, "jev_api_key": "fixture-key"}).to_string()).unwrap();
    // O `env` que não é objeto faz falhar só o repasse do Jev ao Computer Use, que vem depois da gravação.
    std::fs::write(home.path().join(".claude.json"),
        json!({"mcpServers": {"hangar-computer-control": {"command": "tool", "env": "texto"}}}).to_string()).unwrap();
    assert_eq!(save(&state, json!({"notify_finished": null, "jev_model": "outro"})).await, StatusCode::BAD_REQUEST);
    let saved: Value = serde_json::from_slice(&std::fs::read(&preferences).unwrap()).unwrap();
    assert!(saved.get("notify_finished").is_none() && saved["jev_model"] == "outro", "{saved}");
    let resets = || load_state(home.path()).unwrap().resets.into_iter().collect::<Vec<_>>();
    assert_eq!(resets(), ["hangar_prefs/notify_finished"]);
    // Recusada antes de gravar: o valor continua lá, e o registro do outro também.
    assert_eq!(save(&state, json!({"notify_dead": null, "dictation_max_minutes": 31})).await, StatusCode::BAD_REQUEST);
    assert_eq!(resets(), ["hangar_prefs/notify_finished"]);
    // A escolha gravada antes da falha tira o registro velho.
    assert_eq!(save(&state, json!({"notify_finished": true, "jev_model": "terceiro"})).await, StatusCode::BAD_REQUEST);
    assert!(resets().is_empty());
}

#[tokio::test]
async fn an_unreadable_register_does_not_refuse_a_saved_preference() {
    let home = tempfile::tempdir().unwrap();
    let state = state(home.path());
    let register = state_path(home.path());
    std::fs::create_dir_all(register.parent().unwrap()).unwrap();
    std::fs::write(&register, b"{").unwrap();
    assert_eq!(save(&state, json!({"notify_finished": true})).await, StatusCode::OK);
    assert_eq!(std::fs::read(&register).unwrap(), b"{");
}
