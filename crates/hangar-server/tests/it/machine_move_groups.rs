//! Sessão que muda de máquina (#788) dentro de um grupo: o membro troca de máquina na dona, com os
//! vínculos de pai e filha, e o grupo só desta máquina vira grupo entre máquinas pela entrada de sempre.
//! Mesmas três máquinas no processo do `groups_federation.rs` (`casa`, `lab`, `vm`).
#![cfg(unix)]
use crate::fake;
use crate::groups_support::*;

use hangar_server::groups::fed_exit;
use hangar_server::groups::federation;
use hangar_server::groups::outbox::OutboxItem;
use serde_json::{Value, json};

async fn pair(m: &Machine, name: &str, body: Value) -> String {
    let (status, answer) = call(m.addr, "POST", &format!("/api/sessions/{name}/pair"), Some(&body)).await;
    assert_eq!(status, 200, "{answer}");
    answer["gid"].as_str().unwrap().to_owned()
}

/// A sessão `name` de `m` passa a viver em `to`.
async fn move_to(m: &Machine, name: &str, to: &str) {
    let groups = m.state.groups.clone().unwrap();
    fed_exit::move_member(&m.state, &groups, name, to).await.expect("sessão em grupo").unwrap();
}

async fn sidecar_becomes(m: &Machine, name: &str, want: impl Fn(Option<Value>) -> bool + Send + 'static) {
    let path = m.pair.join(format!("{name}.json"));
    fake::wait_until(move || want(read_json(path.clone()))).await;
}

async fn record_becomes(m: &Machine, gid: &str, want: impl Fn(Option<Value>) -> bool + Send + 'static) {
    let path = m.pair.join("groups").join(format!("{gid}.json"));
    fake::wait_until(move || want(read_json(path.clone()))).await;
}

fn has_members(want: &'static [&'static str]) -> impl Fn(Option<Value>) -> bool + Send + 'static {
    move |r| r.is_some_and(|r| members(&r["members"]) == want)
}

fn has_peers(want: &'static [&'static str]) -> impl Fn(Option<Value>) -> bool + Send + 'static {
    move |s| s.is_some_and(|s| peers_of(&s) == want)
}

/// Participante muda a sessão para outra participante: sai daqui na hora, a dona troca o membro e a
/// máquina nova grava o sidecar.
#[tokio::test(flavor = "multi_thread")]
async fn member_moves_between_participants() {
    let n = net().await;
    let gid = pair(&n.casa, "s0", json!({"peers": ["lab::s1", "vm::s2"]})).await;
    sidecar_becomes(&n.lab, "s1", |s| s.is_some()).await;
    move_to(&n.lab, "s1", "vm").await;
    assert!(sidecar(&n.lab, "s1").is_none(), "a sessão não vive mais em lab");
    record_becomes(&n.casa, &gid, has_members(&["casa::s0", "vm::s1", "vm::s2"])).await;
    sidecar_becomes(&n.vm, "s1", has_peers(&["casa::s0", "s2"])).await;
    sidecar_becomes(&n.vm, "s2", has_peers(&["casa::s0", "s1"])).await;
    sidecar_becomes(&n.casa, "s0", has_peers(&["vm::s1", "vm::s2"])).await;
    assert!(sidecar(&n.lab, "s1").is_none(), "o envio da dona não o traz de volta");
}

/// O pai, na dona, muda para outra máquina: a filha ligada em lab passa a apontar para `vm::s0`, e o pai
/// em vm sabe dela.
#[tokio::test(flavor = "multi_thread")]
async fn parent_moves_and_the_child_link_follows() {
    let n = net().await;
    pair(&n.casa, "s0", json!({"peers": ["s1"]})).await;
    let gid = pair(&n.casa, "s0", json!({"peer": "lab::s3", "link": true})).await;
    sidecar_becomes(&n.lab, "s3", |s| s.is_some_and(|s| s["linked_by"] == "casa::s0")).await;
    move_to(&n.casa, "s0", "vm").await;
    assert!(sidecar(&n.casa, "s0").is_none());
    let rec = record(&n.casa, &gid).unwrap();
    assert_eq!(members(&rec["members"]), ["casa::s1", "lab::s3", "vm::s0"]);
    assert_eq!(rec["links"], json!({"lab::s3": "vm::s0"}));
    assert_eq!(peers_of(&sidecar(&n.casa, "s1").unwrap()), ["lab::s3", "vm::s0"]);
    sidecar_becomes(&n.lab, "s3", |s| s.is_some_and(|s| s["linked_by"] == "vm::s0")).await;
    sidecar_becomes(&n.vm, "s0", has_peers(&["casa::s1", "lab::s3"])).await;
    assert_eq!(sidecar(&n.vm, "s0").unwrap()["linked_children"], json!(["lab::s3"]));
}

/// A sessão vai para a máquina da dona e sobra uma máquina só: o grupo vira local comum lá.
#[tokio::test(flavor = "multi_thread")]
async fn moving_into_the_owner_leaves_a_local_group() {
    let n = net().await;
    let gid = pair(&n.casa, "s0", json!({"peers": ["lab::s1"]})).await;
    sidecar_becomes(&n.lab, "s1", |s| s.is_some()).await;
    move_to(&n.lab, "s1", "casa").await;
    record_becomes(&n.casa, &gid, |r| r.is_none()).await;
    for (name, peer) in [("s0", "s1"), ("s1", "s0")] {
        sidecar_becomes(&n.casa, name, move |s| s.is_some_and(|s| s.get("fed").is_none() && peers_of(&s) == [peer])).await;
    }
    assert!(sidecar(&n.lab, "s1").is_none());
}

/// Grupo só desta máquina: entra no grupo entre máquinas com a dona aqui, e o vínculo local de filha
/// segue o pai até lab.
#[tokio::test(flavor = "multi_thread")]
async fn local_group_becomes_a_federated_group() {
    let n = net().await;
    let gid = pair(&n.casa, "s0", json!({"peers": ["s1"]})).await;
    let mut s1 = sidecar(&n.casa, "s1").unwrap();
    assert!(s1.get("fed").is_none(), "o grupo começa só desta máquina: {s1}");
    s1["linked_by"] = json!("s0");
    std::fs::write(n.casa.pair.join("s1.json"), s1.to_string()).unwrap();
    move_to(&n.casa, "s0", "lab").await;
    assert!(sidecar(&n.casa, "s0").is_none());
    let rec = record(&n.casa, &gid).expect("a dona é esta máquina");
    assert_eq!((rec["owner"].clone(), members(&rec["members"])), (json!("casa"), vec!["casa::s1".to_owned(), "lab::s0".to_owned()]));
    assert_eq!(rec["links"], json!({"casa::s1": "lab::s0"}));
    let s1 = sidecar(&n.casa, "s1").unwrap();
    assert_eq!((peers_of(&s1), s1["linked_by"].clone(), s1["fed"]["owner"].clone()), (vec!["lab::s0".to_owned()], json!("lab::s0"), json!("casa")));
    sidecar_becomes(&n.lab, "s0", |s| s.is_some_and(|s| peers_of(&s) == ["casa::s1"] && s["fed"]["owner"] == "casa")).await;
    assert_eq!(sidecar(&n.lab, "s0").unwrap()["linked_children"], json!(["casa::s1"]));
}

/// A sondagem acha a dona nova; a subida da participante, que não pede `with=move`, recebe o registro
/// de sempre (com o campo a mais a versão antiga recusaria o registro inteiro).
#[tokio::test(flavor = "multi_thread")]
async fn owner_support_is_asked_without_changing_the_startup_record() {
    let n = net().await;
    let gid = pair(&n.casa, "s0", json!({"peers": ["lab::s1"]})).await;
    sidecar_becomes(&n.lab, "s1", |s| s.is_some()).await;
    let groups = n.lab.state.groups.clone().unwrap();
    assert!(fed_exit::owner_supports_move(&n.lab.state, &groups, "s1").await.unwrap());
    assert!(fed_exit::owner_supports_move(&n.lab.state, &groups, "s3").await.unwrap(), "sem grupo não há dona a conferir");
    let (status, plain) = call(n.casa.addr, "GET", &format!("/api/groups/{gid}"), None).await;
    assert_eq!(status, 200, "{plain}");
    assert!(plain.get("move").is_none(), "{plain}");
}

/// Ida e volta (casa → lab → casa) com a resposta da primeira mudança perdida: o `Move` dela continua na
/// fila de casa. A volta ganha sidecar em casa, e o `Move` velho sai da fila em vez de levar a sessão de novo.
#[tokio::test(flavor = "multi_thread")]
async fn round_trip_back_home_with_the_first_move_still_queued() {
    let n = net().await;
    let gid = pair(&n.vm, "s1", json!({"peers": ["casa::s0"]})).await;
    sidecar_becomes(&n.casa, "s0", |s| s.is_some()).await;
    peers(&n.casa, &[("lab", n.lab.addr), ("vm", closed_port().await)]);
    move_to(&n.casa, "s0", "lab").await;
    let fed = federation::existing(&n.casa.pair).unwrap();
    assert!(fed.outbox().pending().iter().any(|i| matches!(i, OutboxItem::Move { .. })), "{:?}", fed.outbox().pending());
    // A dona aplicou a primeira, mas casa não soube.
    let first = json!({"op": "move", "protocol": 1, "origin": "casa", "member": "s0", "to": "lab"});
    let (status, answer) = call(n.vm.addr, "POST", &format!("/api/groups/{gid}/ops"), Some(&first)).await;
    assert_eq!(status, 200, "{answer}");
    sidecar_becomes(&n.lab, "s0", has_peers(&["vm::s1"])).await;
    move_to(&n.lab, "s0", "casa").await;
    record_becomes(&n.vm, &gid, has_members(&["casa::s0", "vm::s1"])).await;
    sidecar_becomes(&n.casa, "s0", has_peers(&["vm::s1"])).await;
    assert!(!fed.outbox().pending().iter().any(|i| matches!(i, OutboxItem::Move { .. })), "o Move velho sai da fila: {:?}", fed.outbox().pending());
}
