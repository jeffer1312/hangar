//! Contratos ENG-001–015: catálogo e escrita independem do Python.
use serde_json::{Value, json};

#[tokio::test]
async fn engines_catalog_without_python() {
    let home = tempfile::tempdir().unwrap();
    let (base, task) = crate::common::serve_home(home.path(), |_| {}).await;
    let response = reqwest::Client::new().get(format!("{base}/api/engines")).bearer_auth("fixture-owner").send().await.unwrap();
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    task.abort();
    assert_eq!(status, 200, "catálogo próprio com o Python fora: {body}");
    assert_eq!(body["motores"], json!({}));
    assert_eq!(body["arquivo_corrompido"], false);
    assert_eq!(body["arquivo_caminho"], json!(home.path().join(".claude/engines.json")));
    assert_eq!(body["claude_provider_switch"], true);
}

proptest::proptest! {
    #[test]
    fn engines_reject_misplaced_numeric_separators(digits in "[0-9]{1,40}") {
        for malformed in [format!("_{digits}"),format!("{digits}_"),format!("1__{digits}")] {
            let result = hangar_server::engines::store::positive("context_window", &json!(malformed));
            proptest::prop_assert!(result.is_err());
        }
    }
}
