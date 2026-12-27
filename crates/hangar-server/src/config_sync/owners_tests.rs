//! O cadastro de chaves e os ajustes de sessão indo de um servidor a outro, com os donos de verdade.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use serde_json::{Map, Value, json};

use super::super::{
    apply::Apply,
    apply_run::run_entries,
    bundle::{Bundle, Outcome},
    entries::{Snapshot, adopt_keys, compare, pack, snapshot},
    export::{self, read_json},
    http::full_context,
};
use crate::{
    accounts::{AccountService, environment::AccountEnvironment},
    api_keys::{self, UpdateRequest, transfer},
    config::test_config,
    routes::AppState,
};

const ITEMS: [&str; 3] = ["api_keys", "hangar_prefs", "hangar_settings"];
const TRANSCRIPTION: &str = "hangar_prefs/service:transcription";
const ORGANIZATION: &str = "hangar_prefs/service:organization";

fn server(home: &Path, prefs: Value) -> Arc<AppState> {
    let mut state = AppState::new(test_config("fixture-internal", "fixture-owner"));
    state.accounts = AccountService::new(AccountEnvironment::for_home(home));
    state.hangar_dir = home.join(".hangar");
    state.origins_home = home.to_path_buf();
    let state = Arc::new(state);
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(full_context(&state).preferences, prefs.to_string()).unwrap();
    state
}

fn read(state: &Arc<AppState>) -> Snapshot {
    snapshot(&full_context(state), &ITEMS)
}
fn prefs(state: &Arc<AppState>) -> Value {
    read_json(&full_context(state).preferences).unwrap()
}
fn keys(state: &Arc<AppState>) -> Map<String, Value> {
    transfer::entries(&state.memory_state()).unwrap()
}

async fn take(here: &Arc<AppState>, main: &Arc<AppState>, entries: &[&str]) -> BTreeMap<String, Outcome> {
    let sides = compare(&read(here), &read(main), &BTreeMap::new()).here;
    let expected = entries
        .iter()
        .map(|entry| match sides.get(*entry) {
            Some(hangar_main_machine::Side::Present(hash)) => ((*entry).to_owned(), Some(hash.clone())),
            _ => ((*entry).to_owned(), None),
        })
        .collect();
    let entries: BTreeSet<String> = entries.iter().map(|entry| (*entry).to_owned()).collect();
    let bundle = Bundle::unpack(&pack(&full_context(main), &entries).unwrap().pack().unwrap()).unwrap();
    let apply = Apply::new(full_context(here), bundle, "prova", Default::default());
    run_entries(apply, expected).await.unwrap().outcomes
}

fn applied(outcomes: &BTreeMap<String, Outcome>) -> bool {
    outcomes.values().all(|outcome| matches!(outcome, Outcome::Applied { stored, received, .. } if stored == received))
}

fn groq(secret: &str) -> Value {
    json!({
        "llm_base_url": "https://api.groq.com/openai/v1", "llm_api_key": secret, "llm_model": "um",
        "transcription_providers": [{"id": "groq", "kind": "openai", "name": "", "base_url": "https://api.groq.com/openai/v1",
            "api_key": secret, "model": ""}],
    })
}

#[tokio::test]
async fn the_same_key_keeps_one_id_and_a_rotation_arrives_with_its_services() {
    let homes = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [main, here] = homes.each_ref().map(|home| server(home.path(), groq("gsk_same")));
    let listed = export::export(&full_context(&main), &["api_keys".into()], None, true).unwrap();
    assert_ne!(read(&here).sides, read(&main).sides, "cada máquina deu o seu id");
    adopt_keys(&full_context(&here), &listed).unwrap();
    assert_eq!(read(&here).sides, read(&main).sides);
    assert_eq!(keys(&here), keys(&main));

    let id = keys(&main)["binding/voice_transcription"].as_str().unwrap().to_owned();
    let rotated = UpdateRequest { name: None, base_url: None, secret: Some("gsk_novo".into()) };
    api_keys::update(&main.memory_state(), &id, rotated).unwrap();
    let mut chosen = prefs(&main);
    chosen["llm_model"] = json!("dois");
    std::fs::write(full_context(&main).preferences, chosen.to_string()).unwrap();
    let outcomes = take(&here, &main, &[&format!("api_keys/{id}"), TRANSCRIPTION, ORGANIZATION]).await;
    assert!(outcomes.len() == 3 && applied(&outcomes), "{:?}", outcomes.keys());
    assert_eq!(prefs(&here), prefs(&main), "segredo e modelo chegam juntos");
    assert_eq!(keys(&here)["binding/voice_transcription"], json!(id));
    assert_eq!(read(&here).sides, read(&main).sides);

    // IA local na principal: o serviço fica retido lá, e o vínculo daqui não sai.
    chosen["llm_base_url"] = json!("http://127.0.0.1:8080/v1");
    std::fs::write(full_context(&main).preferences, chosen.to_string()).unwrap();
    transfer::edit(&main.memory_state(), &BTreeSet::new(), |keys| keys.shift_remove("binding/voice_org").is_some()).unwrap();
    assert_eq!(read(&main).sides[ORGANIZATION], hangar_main_machine::Side::Retained);
    let rotate = |secret: &str| {
        let rotated = UpdateRequest { name: None, base_url: None, secret: Some(secret.into()) };
        api_keys::update(&main.memory_state(), &id, rotated).unwrap();
    };
    rotate("gsk_terceiro");
    let key = format!("api_keys/{id}");
    let outcomes = take(&here, &main, &[key.as_str(), TRANSCRIPTION]).await;
    assert!(outcomes.len() == 2 && applied(&outcomes), "{:?}", outcomes.keys());
    assert_eq!(keys(&here)["binding/voice_org"], json!(id));
    let organization = |secret: &str| {
        let now = prefs(&here);
        assert_eq!((&now["llm_api_key"], &now["llm_model"]), (&json!(secret), &json!("dois")), "o serviço que não veio segue a chave");
        assert_eq!(now["llm_base_url"], "https://api.groq.com/openai/v1");
    };
    organization("gsk_terceiro");
    let outcomes = take(&here, &main, &[ORGANIZATION]).await;
    assert_eq!(outcomes[ORGANIZATION], Outcome::refused("config_sync_entry_missing"));
    organization("gsk_terceiro");

    // A cópia manual só das chaves também não deixa os serviços para trás.
    rotate("gsk_quarto");
    let listed = export::export(&full_context(&main), &["api_keys".into()], None, true).unwrap();
    Apply::new(full_context(&here), listed, "manual", Default::default()).apply_item("api_keys").unwrap();
    organization("gsk_quarto");
    assert_eq!(prefs(&here)["transcription_providers"][0]["api_key"], "gsk_quarto");
}

#[tokio::test]
async fn a_manual_copy_keeps_the_link_it_brought_and_drops_the_one_left_behind() {
    let home = tempfile::tempdir().unwrap();
    let here = server(home.path(), groq("gsk_antiga"));
    let old = keys(&here)["binding/voice_org"].as_str().unwrap().to_owned();
    let mut incoming = groq("gsk_outra");
    incoming["transcription_providers"][0]["api_key_id"] = json!("ak_da_origem");
    let mut bundle = Bundle::default();
    bundle.items.insert("hangar_prefs".into(), json!({"prefs": incoming}));
    let mut apply = Apply::new(full_context(&here), bundle, "manual", Default::default());
    apply.apply_item("hangar_prefs").unwrap();
    assert_eq!(prefs(&here)["transcription_providers"][0]["api_key_id"], "ak_da_origem");
    let keys = keys(&here);
    assert!(!keys.contains_key("binding/voice_org") && !keys.contains_key("binding/voice_transcription"));
    // A troca da chave antiga não pode mais cair por cima do que chegou.
    let rotated = UpdateRequest { name: None, base_url: None, secret: Some("gsk_nova".into()) };
    api_keys::update(&here.memory_state(), &old, rotated).unwrap();
    assert_eq!(prefs(&here)["llm_api_key"], "gsk_outra");
}

#[tokio::test]
async fn session_settings_arrive_one_by_one() {
    let homes = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [main, here] = homes.each_ref().map(|home| server(home.path(), json!({})));
    let scope = "hangar_settings/defaults:[\"codex\",\"\",\"\"]";
    let chosen = json!({"model": "", "effort": "high", "permission": ""});
    hangar_runtime::session_defaults::transfer::edit(homes[0].path(), |entries| {
        entries.insert(scope.strip_prefix("hangar_settings/").unwrap().to_owned(), chosen);
        entries.insert("options".into(), json!({"conversation_beta": false, "code_mode": true}));
        true
    })
    .unwrap();
    let outcomes = take(&here, &main, &[scope, "hangar_settings/options"]).await;
    assert!(outcomes.len() == 2 && applied(&outcomes), "{outcomes:?}");
    let saved = crate::session_defaults::saved(homes[1].path(), "codex", "", "").unwrap().unwrap();
    assert_eq!(saved.effort, "high");
    assert!(crate::session_defaults::options(homes[1].path()).unwrap().unwrap().code_mode);
    assert_eq!(read(&here).sides, read(&main).sides);
}
