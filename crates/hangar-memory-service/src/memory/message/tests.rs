use axum::Router;
use axum::http::StatusCode;
use hangar_memory::settings;

use super::super::tests::{SID, config_request, headless, post, state_with};
use super::*;
use crate::host::testing::{TestHost, TestVault};

const ASK: &str = "o aplicativo foi publicado na loja?";

type Transport = fn(&Value) -> Result<Value, Failure>;

/// A memória com uma nota sobre a loja, a busca ligada e a rede trocada por `transport`.
async fn ready(home: &Path, transport: Transport) -> (Arc<MemoryState>, Router) {
    headless(home, "alpha");
    let vault = TestVault::holding("sk-or-TEST-not-a-key");
    let mut st = state_with(home, TestHost { vault, ..TestHost::new(home) });
    Arc::get_mut(&mut st.recall).unwrap().message.transport = Some(transport);
    let st = Arc::new(st);
    let api = super::super::router(st.clone());
    let list = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    let note = json!({"title":"Publicação na loja","body":"O aplicativo saiu no dia 28."});
    post(&api, json!({"action":"save","scope_id":list["scope_id"],"note":note}), None, StatusCode::OK).await;
    config_request(&api, Some(json!({"enabled":true,"each_message":true})), StatusCode::OK).await;
    (st, api)
}

async fn say(api: &Router, text: &str) -> Value {
    post(api, json!({"action":"recall_message","query":text}), Some(SID), StatusCode::OK).await
}

fn answer(request: &Value, chance: f64) -> Value {
    let notes = request["state"]["notas"].as_object().unwrap();
    json!({"answers": notes.keys().map(|n| (n.clone(), json!({"noul": chance}))).collect::<serde_json::Map<_, _>>()})
}

#[tokio::test]
async fn the_note_that_serves_arrives_with_the_message_and_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let (st, api) = ready(dir.path(), |request| {
        assert_eq!(request["provider"], json!({"zdr":true,"data_collection":"deny"}));
        assert_eq!(request["state"]["dono_disse_agora"], ASK);
        Ok(answer(request, THRESHOLD))
    })
    .await;
    let first = say(&api, ASK).await;
    assert_eq!(first["active"], true);
    assert!(first["context"].as_str().unwrap().contains("saiu no dia 28"));
    assert!(hangar_memory::privacy::private_conversation(&st.hangar_dir, SID));
    assert_eq!(say(&api, ASK).await, json!({"active":true,"context":""}));
}

#[tokio::test]
async fn a_note_below_the_threshold_stays_out() {
    let dir = tempfile::tempdir().unwrap();
    let (_st, api) = ready(dir.path(), |request| Ok(answer(request, THRESHOLD - 0.01))).await;
    assert_eq!(say(&api, ASK).await, json!({"active":true,"context":""}));
}

#[tokio::test]
async fn what_the_owner_did_not_write_now_is_never_sent() {
    let dir = tempfile::tempdir().unwrap();
    let (_st, api) = ready(dir.path(), |_| panic!("envio indevido")).await;
    for text in ["Pedido interno do servidor de mentira sobre o aplicativo na loja", "[de: outra] o aplicativo foi para a loja"] {
        assert_eq!(say(&api, text).await, json!({"active":true,"context":""}), "{text}");
    }
    config_request(&api, Some(json!({"enabled":true,"each_message":false})), StatusCode::OK).await;
    assert_eq!(say(&api, ASK).await["active"], false);
}

#[tokio::test]
async fn after_a_failure_the_next_message_does_not_wait_for_the_network() {
    let dir = tempfile::tempdir().unwrap();
    let (st, api) = ready(dir.path(), |_| Err(Failure::Unavailable)).await;
    // `false` leva o hook à busca do primeiro pedido, que não usa a rede.
    assert_eq!(say(&api, ASK).await["active"], false);
    assert!(st.recall.message.paused.lock().unwrap().is_some());
    assert_eq!(say(&api, ASK).await["active"], false);
}

#[tokio::test]
async fn without_the_key_the_choice_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    headless(dir.path(), "alpha");
    let st = Arc::new(state_with(dir.path(), TestHost::new(dir.path())));
    let api = super::super::router(st.clone());
    config_request(&api, Some(json!({"enabled":true,"each_message":true})), StatusCode::CONFLICT).await;
    assert!(!settings::read(&st.hangar_dir).unwrap().each_message);
}

#[test]
fn an_answer_without_every_note_is_refused() {
    let answer = json!({"answers":{"n0":{"noul":0.9},"n1":{"noul":"alto"}}});
    assert_eq!(decision::chances(&answer, 1).unwrap(), [0.9]);
    assert_eq!(decision::chances(&answer, 2), Err(Failure::Rejected(200)));
}

#[test]
fn the_last_reply_comes_from_the_end_of_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("conversa.jsonl");
    let line = |kind: &str, text: &str| {
        json!({"type":kind,"uuid":text,"message":{"role":kind,"content":[{"type":"text","text":text}]}}).to_string()
    };
    let key = ["sk", "or-v1-0123456789abcdef"].join("-");
    let long = "x".repeat(usize::try_from(TAIL_BYTES).unwrap());
    let lines = [line("assistant", "Fala antiga"), line("user", &long), line("assistant", &format!("Use {key}{} Falta conferir a loja", ".".repeat(BEFORE_CHARS - 30))), line("user", ASK)];
    std::fs::write(&path, lines.join("\n")).unwrap();
    let scope: Scope = serde_json::from_value(json!({
        "provider":"claude","name":"tema","key":null,"sid":null,"project":"p","transcript":path,"transfer":null,
        "claude_terminal":false,"public_life":"","cwd":"/","life":"","generation":1
    }))
    .unwrap();
    let last = last_reply(&scope).unwrap();
    assert!(last.ends_with("Falta conferir a loja") && !last.contains("0123456789abcdef"), "{last}");
}
