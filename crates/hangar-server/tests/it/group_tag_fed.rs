//! Etiqueta do grupo entre máquinas: a dona grava em `groups/<gid>.tag`, sobe a versão e leva a etiqueta
//! às outras pelo envio de sempre; a máquina que não é dona pede à dona. Máquina antiga (dona sem a rota,
//! participante que recusa o campo) é simulada por um servidor que responde como a versão de antes.
#![cfg(unix)]
use crate::fake;
use crate::groups_support::*;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use hangar_server::groups::federation;
use serde_json::{Value, json};

async fn put_tag(m: &Machine, name: &str, body: Value) -> (u16, Value) {
    call(m.addr, "PUT", &format!("/api/sessions/{name}/pair/tag"), Some(&body)).await
}

/// `casa::s0` + `lab::s3`, dona `casa`, já confirmado nas duas.
async fn fed_group(n: &Net) -> String {
    let (status, body) = call(n.casa.addr, "POST", "/api/sessions/s0/pair", Some(&json!({"peers": ["lab::s3"]}))).await;
    assert_eq!(status, 200, "{body}");
    // O protocolo sai depois da resposta: quem conta recados depois disto não o confunde com a etiqueta.
    let (casa, lab) = (n.casa.sink.clone(), n.lab.sink.clone());
    fake::wait_until(move || casa.count("s0") == 1 && lab.count("s3") == 1).await;
    body["gid"].as_str().unwrap().to_owned()
}

fn tag_of(m: &Machine, name: &str) -> Value { sidecar(m, name).map(|s| s["tag"].clone()).unwrap_or(Value::Null) }

async fn tag_becomes(m: &Machine, name: &str, want: Value) {
    let (pair, name) = (m.pair.clone(), name.to_owned());
    fake::wait_until(move || read_json(pair.join(format!("{name}.json"))).is_some_and(|s| s["tag"] == want)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_owner_writes_bumps_and_pushes() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let before = record(&n.casa, &gid).unwrap()["version"].as_u64().unwrap();
    let told = (inputs(&n.casa, "s0"), inputs(&n.lab, "s3"));
    let want = json!({"label": "front", "color": "green"});
    let (status, body) = put_tag(&n.casa, "s0", json!({"label": "front", "color": "green"})).await;
    assert_eq!((status, body.clone()), (200, json!({"tag": want, "version": before + 1})), "{body}");
    assert_eq!(record(&n.casa, &gid).unwrap()["version"], before + 1);
    assert!(record(&n.casa, &gid).unwrap().get("tag").is_none(), "o registro não ganha campo");
    assert_eq!(read_json(n.casa.pair.join(format!("groups/{gid}.tag"))), Some(want.clone()));
    assert_eq!(tag_of(&n.casa, "s0"), want);
    tag_becomes(&n.lab, "s3", want.clone()).await;
    assert_eq!(sidecar(&n.lab, "s3").unwrap()["fed"]["version"], before + 1);
    // A mesma etiqueta de novo não sobe a versão.
    assert_eq!(put_tag(&n.casa, "s0", json!({"label": "front", "color": "green"})).await.1["version"], before + 1);
    assert_eq!((inputs(&n.casa, "s0"), inputs(&n.lab, "s3")), told, "a etiqueta não acorda ninguém");
    // O registro de sempre não leva a etiqueta; só quem pede `with=tag`.
    let (_, plain) = call(n.casa.addr, "GET", &format!("/api/groups/{gid}"), None).await;
    assert!(plain.get("tag").is_none(), "{plain}");
    let (_, tagged) = call(n.casa.addr, "GET", &format!("/api/groups/{gid}?with=tag"), None).await;
    assert_eq!(tagged["tag"], want);
}

#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_participant_asks_the_owner() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let before = record(&n.casa, &gid).unwrap()["version"].as_u64().unwrap();
    let want = json!({"label": "api", "color": "violet"});
    let (status, body) = put_tag(&n.lab, "s3", json!({"label": "api", "color": "violet"})).await;
    assert_eq!((status, body.clone()), (200, json!({"tag": want, "version": before + 1})), "{body}");
    assert_eq!(read_json(n.casa.pair.join(format!("groups/{gid}.tag"))), Some(want.clone()), "quem manda é a dona");
    assert_eq!(tag_of(&n.casa, "s0"), want);
    tag_becomes(&n.lab, "s3", want).await;
    // Apagar pela participante também passa pela dona.
    assert_eq!(put_tag(&n.lab, "s3", json!({})).await.1["tag"], Value::Null);
    assert!(!n.casa.pair.join(format!("groups/{gid}.tag")).exists());
    tag_becomes(&n.lab, "s3", Value::Null).await;
    let code = |(s, b): (u16, Value)| (s, b["detail"]["code"].clone());
    assert_eq!(code(put_tag(&n.lab, "s3", json!({"color": "red"})).await), (422, json!("erro_grupo_cor_invalida")));
}

/// Servidor que responde como uma versão de antes. `old_owner`: sem nenhuma rota de etiqueta (404 sem
/// código). Senão, participante que recusa o campo `tag` com 422 e guarda os corpos aceitos.
async fn old_machine(id: &'static str, seen: Arc<Mutex<Vec<Value>>>) -> SocketAddr {
    let reply = |status: axum::http::StatusCode, body: Value| (status, [("content-type", "application/json")], body.to_string());
    let app = Router::new().route("/api/groups/{gid}", axum::routing::put(move |raw: axum::body::Bytes| {
        let seen = seen.clone();
        async move {
            let body: Value = serde_json::from_slice(&raw).unwrap();
            if body.get("tag").is_some() {
                return reply(axum::http::StatusCode::UNPROCESSABLE_ENTITY, json!({"detail": {"code": "erro_corpo_invalido"}}));
            }
            seen.lock().unwrap().push(body.clone());
            reply(axum::http::StatusCode::OK, json!({"protocol": 1, "version": body["version"], "members": ["s3"], "server_id": id}))
        }
    })).fallback(move || async move { reply(axum::http::StatusCode::NOT_FOUND, json!({"detail": "Not Found"})) });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

/// A participante antiga recusa o campo: recebe o mesmo envio sem ele, e a fila não o dá por recusado.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_old_participant_gets_the_push_without_tag() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    peers(&n.casa, &[("lab", old_machine("lab", seen.clone()).await), ("vm", n.vm.addr)]);
    let (status, body) = put_tag(&n.casa, "s0", json!({"label": "x", "color": "blue"})).await;
    assert_eq!(status, 200, "{body}");
    let version = body["version"].clone();
    let got = seen.clone();
    fake::wait_until(move || got.lock().unwrap().iter().any(|b| b["version"] == version)).await;
    assert!(seen.lock().unwrap().iter().all(|b| b.get("tag").is_none()));
    let fed = federation::existing(&n.casa.pair).unwrap();
    let outbox = fed.clone();
    fake::wait_until(move || outbox.outbox().pending().is_empty()).await;
    assert_eq!(n.casa.python.diag().iter().filter(|e| e["evento"] == "rust.groups_outbox_refused").count(), 0, "não virou recusa");
}

/// Dona de antes, sem a rota: a participante diz para atualizar a dona e não grava nada.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_old_owner_is_refused_with_code() {
    let n = net().await;
    peers(&n.lab, &[("old", old_machine("old", Arc::default()).await)]);
    std::fs::create_dir_all(&n.lab.pair).unwrap();
    std::fs::write(n.lab.pair.join("s3.json"), json!({"peers": ["old::x"], "task": "", "gid": "g9", "harness": {},
        "fed": {"owner": "old", "local": false, "version": 2}}).to_string()).unwrap();
    let (status, body) = put_tag(&n.lab, "s3", json!({"label": "x"})).await;
    assert_eq!((status, body["detail"]["code"].clone()), (409, json!("erro_grupo_dono_antigo")), "{body}");
    assert_eq!(tag_of(&n.lab, "s3"), Value::Null);
    // Dona fora do ar: o código que já existe.
    peers(&n.lab, &[("old", closed_port().await)]);
    let (status, body) = put_tag(&n.lab, "s3", json!({"label": "x"})).await;
    assert_eq!((status, body["detail"]["code"].clone()), (502, json!("erro_grupo_dono_indisponivel")), "{body}");
}

/// A participante que volta pede o registro com a etiqueta: sem ela, gravaria a versão nova sem a
/// etiqueta e ignoraria o envio que a traz.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_restart_asks_with_tag() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let want = json!({"label": "volta", "color": "lime"});
    assert_eq!(put_tag(&n.casa, "s0", want.clone()).await.0, 200);
    tag_becomes(&n.lab, "s3", want.clone()).await;
    let version = record(&n.casa, &gid).unwrap()["version"].as_u64().unwrap();
    // A lab perdeu a última versão (estava fora): sidecar da versão anterior, sem etiqueta.
    let mut s = sidecar(&n.lab, "s3").unwrap();
    s.as_object_mut().unwrap().remove("tag");
    s["fed"]["version"] = json!(version - 1);
    std::fs::write(n.lab.pair.join("s3.json"), s.to_string()).unwrap();
    federation::spawn(n.lab.state.clone()).expect("máquina com id").await.unwrap();
    assert_eq!(tag_of(&n.lab, "s3"), want);
    assert_eq!(sidecar(&n.lab, "s3").unwrap()["fed"]["version"], version);
}

/// Fusão na dona: fica a etiqueta do grupo que sobrevive, e o grupo absorvido não a troca.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_merge_keeps_the_survivor_tag() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let survivor = json!({"label": "a", "color": "pink"});
    assert_eq!(put_tag(&n.casa, "s0", survivor.clone()).await.0, 200);
    let (status, _) = call(n.casa.addr, "POST", "/api/sessions/s1/pair", Some(&json!({"peers": ["s2"]}))).await;
    assert_eq!(status, 200);
    assert_eq!(put_tag(&n.casa, "s1", json!({"label": "b", "color": "slate"})).await.0, 200);
    let (status, body) = call(n.casa.addr, "POST", "/api/sessions/s0/pair", Some(&json!({"peers": ["s1"]}))).await;
    assert_eq!((status, body["gid"].clone()), (200, json!(gid)), "{body}");
    for name in ["s0", "s1", "s2"] { assert_eq!(tag_of(&n.casa, name), survivor, "{name}"); }
    assert_eq!(read_json(n.casa.pair.join(format!("groups/{gid}.tag"))), Some(survivor.clone()));
    tag_becomes(&n.lab, "s3", survivor).await;
}

/// Grupo de uma máquina com etiqueta que vira entre máquinas: a etiqueta vai junto, para a dona e as outras.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_local_group_keeps_its_tag_when_it_crosses() {
    let n = net().await;
    let (status, _) = call(n.casa.addr, "POST", "/api/sessions/s0/pair", Some(&json!({"peers": ["s1"]}))).await;
    assert_eq!(status, 200);
    let want = json!({"label": "local", "color": "amber"});
    assert_eq!(put_tag(&n.casa, "s0", want.clone()).await.0, 200);
    let (status, body) = call(n.casa.addr, "POST", "/api/sessions/s0/pair", Some(&json!({"peers": ["lab::s3"]}))).await;
    assert_eq!(status, 200, "{body}");
    let gid = body["gid"].as_str().unwrap();
    assert_eq!(read_json(n.casa.pair.join(format!("groups/{gid}.tag"))), Some(want.clone()));
    assert_eq!((tag_of(&n.casa, "s0"), tag_of(&n.casa, "s1")), (want.clone(), want.clone()));
    tag_becomes(&n.lab, "s3", want).await;
}

/// `.tag` ilegível na dona vale como sem etiqueta: o registro com `with=tag`, a fusão e o envio às outras
/// máquinas seguem, em vez de travar o grupo por causa da etiqueta.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_unreadable_tag_counts_as_none() {
    let n = net().await;
    let gid = fed_group(&n).await;
    let broken = n.casa.pair.join(format!("groups/{gid}.tag"));
    std::fs::write(&broken, b"{torto").unwrap();
    let (status, tagged) = call(n.casa.addr, "GET", &format!("/api/groups/{gid}?with=tag"), None).await;
    assert_eq!((status, tagged["tag"].clone()), (200, Value::Null), "{tagged}");
    let (status, body) = call(n.casa.addr, "POST", "/api/sessions/s0/pair", Some(&json!({"peers": ["s1"]}))).await;
    assert_eq!((status, body["gid"].clone()), (200, json!(gid)), "{body}");
    // O envio lê o `.tag` de novo: torto outra vez, a saída de s1 ainda chega à lab.
    std::fs::write(&broken, b"{torto").unwrap();
    let (status, body) = call(n.casa.addr, "DELETE", "/api/sessions/s1/pair", None).await;
    assert_eq!(status, 200, "{body}");
    let version = record(&n.casa, &gid).unwrap()["version"].clone();
    let pair = n.lab.pair.clone();
    fake::wait_until(move || read_json(pair.join("s3.json")).is_some_and(|s| s["fed"]["version"] == version)).await;
}

/// Dona que responde sem a versão da etiqueta: recusa com código, nunca versão 0.
#[tokio::test(flavor = "multi_thread")]
async fn group_tag_fed_owner_answer_without_version_is_refused() {
    let n = net().await;
    let reply = |body: Value| (axum::http::StatusCode::OK, [("content-type", "application/json")], body.to_string());
    let app = Router::new().route("/api/groups/{gid}/tag", axum::routing::put(move || async move {
        reply(json!({"tag": {"label": "x"}, "server_id": "odd"}))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    peers(&n.lab, &[("odd", addr)]);
    std::fs::create_dir_all(&n.lab.pair).unwrap();
    std::fs::write(n.lab.pair.join("s3.json"), json!({"peers": ["odd::x"], "task": "", "gid": "g9", "harness": {},
        "fed": {"owner": "odd", "local": false, "version": 2}}).to_string()).unwrap();
    let (status, body) = put_tag(&n.lab, "s3", json!({"label": "x"})).await;
    assert_eq!((status, body["detail"]["code"].clone()), (502, json!("erro_grupo_dono_indisponivel")), "{body}");
}
