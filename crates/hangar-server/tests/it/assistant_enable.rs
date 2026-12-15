//! O Assistente liga sozinho uma vez só, não liga com peer calado e, com duas máquinas ligadas, fica a que
//! ligou primeiro.
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use futures_util::future::BoxFuture;
use hangar_api::assistant::{Message, MessageKind, Settings};
use hangar_server::assistant::enable::{Probe, auto_enable, settle_conflict};
use hangar_server::routes::AppState;
use serde_json::{Value, json};

use crate::fake::config;

/// Esta máquina tem `claude`, conta lida e integração de leitura; os peers respondem o que o teste manda.
struct Fake {
    peers: Vec<(String, Result<Value, String>)>,
}

impl Probe for Fake {
    fn claude_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    fn read_integration(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { true })
    }

    fn peers(&self) -> BoxFuture<'_, Vec<(String, Result<Value, String>)>> {
        let peers = self.peers.clone();
        Box::pin(async move { peers })
    }
}

fn peer(answer: Result<Value, String>) -> Fake {
    Fake { peers: vec![("notebook".to_owned(), answer)] }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 15, 11, 0, 0).unwrap()
}

fn state(dir: &Path) -> Arc<AppState> {
    let mut state = AppState::new(config("127.0.0.1"));
    state.hangar_dir = dir.to_path_buf();
    Arc::new(state)
}

fn settings(state: &AppState) -> Settings {
    state.assistant.store(&state.hangar_dir).unwrap().settings().unwrap()
}

fn messages(state: &AppState) -> Vec<Message> {
    state.assistant.store(&state.hangar_dir).unwrap().messages(None, 50).unwrap()
}

#[tokio::test]
async fn assistant_enable_first_integration_turns_on_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let fake = peer(Ok(json!({"enabled": false})));

    assert!(auto_enable(&state, &fake, now()).await.unwrap(), "a primeira integração de leitura liga o Assistente");
    let on = settings(&state);
    assert!(on.enabled);
    assert!(!on.configured, "ligar sozinho não conta como o dono mexer");
    assert_eq!(on.enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"));
    let welcome = messages(&state);
    assert_eq!(welcome.len(), 1);
    assert_eq!(welcome[0].kind, MessageKind::System);

    let later = now() + chrono::Duration::hours(1);
    assert!(!auto_enable(&state, &fake, later).await.unwrap(), "a segunda integração não liga de novo");
    assert_eq!(messages(&state).len(), 1, "a boas-vindas não se repete");
    assert_eq!(settings(&state).enabled_at.as_deref(), Some("2026-12-15T11:00:00Z"));
}

#[tokio::test]
async fn assistant_enable_silent_peer_keeps_it_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());

    let fake = peer(Err("peer_unreachable".to_owned()));
    assert!(!auto_enable(&state, &fake, now()).await.unwrap());
    assert!(!settings(&state).enabled, "peer calado bloqueia o liga-sozinho");
    assert!(messages(&state).is_empty());

    let fake = peer(Ok(json!({"enabled": true, "machine": "notebook"})));
    assert!(!auto_enable(&state, &fake, now()).await.unwrap());
    assert!(!settings(&state).enabled, "peer ligado também bloqueia");
}

#[tokio::test]
async fn assistant_enable_two_on_the_newer_turns_off() {
    let dir = tempfile::tempdir().unwrap();
    let state = state(dir.path());
    let store = state.assistant.store(&state.hangar_dir).unwrap();
    let mine = Settings { enabled: true, configured: true, enabled_at: Some("2026-12-15T10:00:00Z".into()), ..Settings::default() };
    store.save_settings(mine, now()).unwrap();

    let newer = peer(Ok(json!({"enabled": true, "machine": "notebook", "settings": {"enabled_at": "2026-12-15T10:30:00Z"}})));
    assert_eq!(settle_conflict(&state, &newer, now()).await.unwrap(), None, "esta ligou primeiro e fica");
    assert!(settings(&state).enabled);
    assert!(messages(&state).is_empty());

    let older = peer(Ok(json!({"enabled": true, "machine": "notebook", "settings": {"enabled_at": "2026-12-14T09:00:00Z"}})));
    assert_eq!(settle_conflict(&state, &older, now()).await.unwrap().as_deref(), Some("notebook"));
    let off = settings(&state);
    assert!(!off.enabled, "a que ligou depois se desliga");
    assert_eq!(off.enabled_at, None);
    let notice = messages(&state).pop().expect("o desligar fica à vista na conversa");
    assert_eq!(notice.kind, MessageKind::System);
    assert!(notice.text.contains("notebook"), "a mensagem diz qual máquina ficou: {}", notice.text);
}
