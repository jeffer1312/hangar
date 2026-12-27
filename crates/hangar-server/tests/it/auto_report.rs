//! `GET`/`PUT /api/auto-report`: o consentimento do relatório automático da atualização. Só o dono lê
//! ou muda; ausente é `null` (ainda não respondido).
use serde_json::{Value, json};

const OWNER: &str = "fixture-owner";

struct Fixture { home: tempfile::TempDir, base: String, task: tokio::task::JoinHandle<()> }

impl Drop for Fixture { fn drop(&mut self) { self.task.abort(); } }

impl Fixture {
    async fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let (base, task) = crate::common::serve_home(home.path(), |_| {}).await;
        Self { home, base, task }
    }

    async fn call(&self, owner: bool, headers: &[(&str, &str)], body: Option<&str>) -> (u16, Value) {
        let client = reqwest::Client::new();
        let url = format!("{}/api/auto-report", self.base);
        let mut req = match body {
            Some(body) => client.put(url).header("content-type", "application/json").body(body.to_owned()),
            None => client.get(url),
        };
        if owner { req = req.bearer_auth(OWNER); }
        for (k, v) in headers { req = req.header(*k, *v); }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        (status, serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap_or(Value::Null))
    }
}

fn code_of(body: &Value) -> &Value { &body["detail"]["code"] }

#[tokio::test(flavor = "multi_thread")]
async fn unanswered_is_null_and_put_is_kept() {
    let f = Fixture::start().await;
    assert_eq!(f.call(true, &[], None).await, (200, json!({"auto_report": null})));
    assert_eq!(f.call(true, &[], Some(r#"{"auto_report": true}"#)).await, (200, json!({"auto_report": true})));
    assert_eq!(f.call(true, &[], None).await, (200, json!({"auto_report": true})));
    let saved: Value = serde_json::from_slice(&std::fs::read(f.home.path().join(".hangar/auto-report.json")).unwrap()).unwrap();
    assert_eq!(saved, json!({"auto_report": true}));
    assert_eq!(f.call(true, &[], Some(r#"{"auto_report": false}"#)).await, (200, json!({"auto_report": false})));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_reads_or_changes_it() {
    let f = Fixture::start().await;
    let (status, body) = f.call(false, &[], None).await;
    assert_eq!((status, code_of(&body)), (403, &json!("auto_report_owner_only")));
    let (status, body) = f.call(true, &[("x-hangar-guest", "1")], Some(r#"{"auto_report": true}"#)).await;
    assert_eq!((status, code_of(&body)), (403, &json!("auto_report_owner_only")));
    assert!(!f.home.path().join(".hangar/auto-report.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn body_outside_the_contract_is_400() {
    let f = Fixture::start().await;
    for body in [r#"{"auto_report": "sim"}"#, r#"{"auto_report": null}"#, r#"{"auto_report": true, "x": 1}"#, "{}", "nada"] {
        let (status, reply) = f.call(true, &[], Some(body)).await;
        assert_eq!((status, code_of(&reply)), (400, &json!("auto_report_invalid")), "{body}");
    }
    assert_eq!(f.call(true, &[], None).await, (200, json!({"auto_report": null})));
}
