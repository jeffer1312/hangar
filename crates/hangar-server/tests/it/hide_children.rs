//! A escolha de esconder as filhas é uma só: gravada numa máquina, vale na outra, e só o dono a muda.
use serde_json::{Value, json};

struct Fixture {
    home: tempfile::TempDir,
    url: String,
    task: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let (base, task) = crate::common::serve_home(home.path(), |_| {}).await;
        Self { home, url: format!("{base}/api/hide-children"), task }
    }

    async fn send(&self, method: reqwest::Method, token: Option<&str>, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, &self.url);
        if let Some(token) = token { request = request.bearer_auth(token); }
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn get(&self) -> (u16, Value) { self.send(reqwest::Method::GET, Some("fixture-owner"), None).await }
    async fn put(&self, body: Value) -> (u16, Value) { self.send(reqwest::Method::PUT, Some("fixture-owner"), Some(body)).await }
}

impl Drop for Fixture { fn drop(&mut self) { self.task.abort(); } }

#[tokio::test]
async fn a_choice_relayed_by_another_machine_counts_only_when_newer() {
    let fixture = Fixture::start().await;
    assert_eq!(fixture.get().await, (200, json!({"enabled": false, "stamp": 0, "origin": ""})));
    let relayed = |enabled: bool, stamp: i64| json!({"enabled": enabled, "version": {"stamp": stamp, "origin": "desktop"}});
    assert_eq!(fixture.put(relayed(true, 200)).await, (200, json!({"enabled": true, "stamp": 200, "origin": "desktop"})));
    assert_eq!(fixture.put(relayed(false, 100)).await.1, json!({"enabled": true, "stamp": 200, "origin": "desktop"}));
    let (status, chosen) = fixture.put(json!({"enabled": false})).await;
    assert_eq!((status, &chosen["enabled"]), (200, &json!(false)));
    assert!(chosen["stamp"].as_i64().unwrap() > 200);
    assert_eq!(fixture.get().await.1, chosen);
    let seen_elsewhere = chosen["stamp"].as_i64().unwrap() + 3_600_000;
    let ahead = fixture.put(json!({"enabled": true, "known": seen_elsewhere})).await.1;
    assert_eq!((&ahead["enabled"], &ahead["stamp"]), (&json!(true), &json!(seen_elsewhere + 1)), "o aparelho já viu uma escolha mais nova");
}

/// O plugin pmedico lê este arquivo, nesta pasta, para dar nome à sessão coordenadora.
#[tokio::test]
async fn the_file_keeps_the_field_the_pmedico_plugin_reads() {
    let fixture = Fixture::start().await;
    fixture.put(json!({"enabled": true})).await;
    let saved: Value = serde_json::from_slice(&std::fs::read(fixture.home.path().join(".hangar/hide-children.json")).unwrap()).unwrap();
    assert_eq!(saved["enabled"], json!(true));
}

#[tokio::test]
async fn invalid_body_or_stranger_changes_nothing() {
    let fixture = Fixture::start().await;
    for body in [json!({}), json!({"enabled": "sim"}), json!({"enabled": true, "extra": 1}), json!({"enabled": true, "version": {"stamp": 1}})] {
        assert_eq!(fixture.put(body.clone()).await.0, 422, "{body}");
    }
    let (status, reply) = fixture.send(reqwest::Method::PUT, None, Some(json!({"enabled": true}))).await;
    assert_eq!((status, &reply["detail"]["code"]), (403, &json!("hide_children_owner_only")));
    assert_eq!(fixture.get().await.1["stamp"], json!(0));
}
