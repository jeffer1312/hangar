//! Etiqueta do grupo numa máquina só: `PUT /api/sessions/{name}/pair/tag` grava em todos os membros
//! daqui, sem acordar ninguém, e as recusas do contrato. O grupo entre máquinas está em `group_tag_fed`.
#![cfg(unix)]
use crate::groups_support::*;

use std::sync::atomic::Ordering;

use serde_json::{Value, json};

async fn put_tag(m: &Machine, name: &str, body: Value) -> (u16, Value) {
    call(m.addr, "PUT", &format!("/api/sessions/{name}/pair/tag"), Some(&body)).await
}

async fn group_of(m: &Machine, name: &str, peers: &[&str]) -> String {
    let (status, body) = call(m.addr, "POST", &format!("/api/sessions/{name}/pair"), Some(&json!({"peers": peers}))).await;
    assert_eq!(status, 200, "{body}");
    body["gid"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn group_tag_reaches_every_local_member_without_waking_them() {
    let dir = tempfile::tempdir().unwrap();
    let m = machine(dir.path(), "casa").await;
    group_of(&m, "s0", &["s1", "s2"]).await;
    let told: Vec<usize> = ["s0", "s1", "s2"].iter().map(|n| inputs(&m, n)).collect();
    let changes = m.changes.load(Ordering::SeqCst);
    let (status, body) = put_tag(&m, "s1", json!({"label": "  front  ", "color": "blue"})).await;
    assert_eq!(status, 200, "{body}");
    let want = json!({"label": "front", "color": "blue"});
    assert_eq!(body, json!({"tag": want, "version": 0}));
    for name in ["s0", "s1", "s2"] { assert_eq!(sidecar(&m, name).unwrap()["tag"], want, "{name}"); }
    assert!(m.changes.load(Ordering::SeqCst) > changes, "a lista é avisada");
    let (status, seen) = call(m.addr, "GET", "/api/sessions/s2/group", None).await;
    assert_eq!((status, seen["tag"].clone()), (200, want), "{seen}");
    // Vazio e nulo apagam; o arquivo volta ao formato de antes.
    let (status, body) = put_tag(&m, "s0", json!({"label": "", "color": null})).await;
    assert_eq!((status, body), (200, json!({"tag": null, "version": 0})));
    for name in ["s0", "s1", "s2"] { assert!(sidecar(&m, name).unwrap().get("tag").is_none(), "{name}"); }
    let (_, seen) = call(m.addr, "GET", "/api/sessions/s0/group", None).await;
    assert_eq!(seen["tag"], Value::Null);
    assert_eq!(["s0", "s1", "s2"].iter().map(|n| inputs(&m, n)).collect::<Vec<_>>(), told, "a etiqueta não manda recado nem protocolo");
}

#[tokio::test(flavor = "multi_thread")]
async fn group_tag_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let m = machine(dir.path(), "casa").await;
    group_of(&m, "s0", &["s1"]).await;
    let code = |(status, body): (u16, Value)| (status, body["detail"]["code"].as_str().unwrap_or_default().to_owned());
    assert_eq!(code(put_tag(&m, "s2", json!({"label": "x"})).await), (409, "erro_sem_grupo".into()));
    assert_eq!(code(put_tag(&m, "s0", json!({"color": "red"})).await), (422, "erro_grupo_cor_invalida".into()));
    assert_eq!(code(put_tag(&m, "s0", json!({"label": "a".repeat(13)})).await), (422, "erro_grupo_etiqueta_invalida".into()));
    assert_eq!(code(put_tag(&m, "s0", json!({"label": "a\nb"})).await), (422, "erro_grupo_etiqueta_invalida".into()));
    assert_eq!(code(put_tag(&m, "s0", json!({"label": "x", "gid": "g"})).await), (422, "erro_corpo_invalido".into()));
    assert!(sidecar(&m, "s0").unwrap().get("tag").is_none(), "recusa não grava");
    // Doze caracteres contam como a pessoa os vê, não em bytes.
    let (status, body) = put_tag(&m, "s0", json!({"label": "ação-ãéíóúç", "color": "violet"})).await;
    assert_eq!((status, body["tag"]["label"].clone()), (200, json!("ação-ãéíóúç")), "{body}");
    std::fs::write(m.pair.join("s3.json"), json!({"peers": [], "task": "", "gid": "o1", "harness": {}, "orq": true}).to_string()).unwrap();
    assert_eq!(code(put_tag(&m, "s3", json!({"label": "x"})).await), (409, "erro_sessao_orq".into()));
}

/// Na fusão fica a etiqueta do grupo que sobrevive; quem entra nunca troca a dele.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_merge_keeps_the_survivor_tag() {
    let dir = tempfile::tempdir().unwrap();
    let m = machine(dir.path(), "casa").await;
    let survivor = group_of(&m, "s0", &["s1"]).await;
    assert_eq!(put_tag(&m, "s0", json!({"label": "a", "color": "green"})).await.0, 200);
    group_of(&m, "s2", &["s3"]).await;
    assert_eq!(put_tag(&m, "s2", json!({"label": "b", "color": "pink"})).await.0, 200);
    assert_eq!(group_of(&m, "s0", &["s2"]).await, survivor);
    for name in ["s0", "s1", "s2", "s3"] { assert_eq!(sidecar(&m, name).unwrap()["tag"], json!({"label": "a", "color": "green"}), "{name}"); }
}
