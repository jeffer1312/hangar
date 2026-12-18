//! O índice das integrações para os agentes (contrato C6): o servidor grava `integrations-index.json` quando uma
//! integração muda e a cada volta da frota, com as daqui e as de outras máquinas, e o `who_am_i` repete a linha.
use std::time::Duration;

use hangar_server::integrations::agent_index;
use serde_json::{Value, json};
use tokio::sync::watch::Receiver;

use crate::fake::{OWNER, client};
use crate::integrations_remote_caller::{closed_port, hide, pair, write_peers};
use crate::mcp_integrations::{McpClient, SceneBuilder, TestScene, pane_key, structured};

const LIMIT: Duration = Duration::from_secs(60);

fn index(scene: &TestScene) -> Vec<Value> {
    let raw = std::fs::read(scene.state.hangar_dir.join("integrations-index.json")).expect("índice gravado");
    serde_json::from_slice(&raw).unwrap()
}

/// O índice é regravado em segundo plano depois da mudança: espera cada regravação até a condição valer, com o
/// prazo do teste como teto. `rounds` assina antes da mudança, para não perder a regravação dela.
async fn index_until(scene: &TestScene, rounds: &mut Receiver<u64>, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    loop {
        let path = scene.state.hangar_dir.join("integrations-index.json");
        if let Some(items) = std::fs::read(&path).ok().and_then(|raw| serde_json::from_slice::<Vec<Value>>(&raw).ok())
            && done(&items)
        {
            return items;
        }
        rounds.changed().await.unwrap();
    }
}

fn entry<'a>(items: &'a [Value], id: &str) -> Option<&'a Value> {
    items.iter().find(|item| item["id"] == id)
}

async fn who_am_i(scene: &TestScene) -> Value {
    let mut mcp = McpClient::open(scene.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
    structured(&mcp.call("who_am_i", json!({})).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_index_lists_both_machines_and_follows_changes() {
    tokio::time::timeout(LIMIT, async {
        let mut rounds = agent_index::subscribe();
        let pair = pair().await;
        let items = index_until(&pair.caller, &mut rounds, |items| entry(items, "gmail@notebook").is_some()).await;
        assert_eq!(
            entry(&items, "gmail@notebook"),
            Some(&json!({"id": "gmail@notebook", "name": "Integração gmail", "where": "notebook", "state": "ready", "writes": "ask"})),
            "a volta da frota grava a remota: {items:?}"
        );

        // A integração daqui entra quando muda pela API; a política `allow_all` é escrita livre.
        pair.caller.register_http("linear", &pair.mock.url());
        let resp = client()
            .patch(format!("http://{}/api/integrations/linear", pair.caller.addr))
            .bearer_auth(OWNER)
            .json(&json!({"policy": "allow_all"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let items = index_until(&pair.caller, &mut rounds, |items| entry(items, "linear").is_some()).await;
        assert_eq!(entry(&items, "linear").map(|e| (&e["where"], &e["state"], &e["writes"])), Some((&json!("local"), &json!("ready"), &json!("free"))), "{items:?}");

        let line = who_am_i(&pair.caller).await["integrations"].as_str().unwrap_or_default().to_owned();
        assert!(line.starts_with("[hangar] Integrações") && line.contains("gmail@notebook") && line.contains("linear ("), "{line}");

        // "Usar daqui" tira a remota da linha dos agentes.
        assert_eq!(hide(&pair.caller, "gmail@dona", true).await.0, 200);
        index_until(&pair.caller, &mut rounds, |items| entry(items, "gmail@notebook").is_none()).await;
        assert_eq!(hide(&pair.caller, "gmail@dona", false).await.0, 200);
        index_until(&pair.caller, &mut rounds, |items| entry(items, "gmail@notebook").is_some()).await;

        // Presa a um projeto na dona: fora da linha de toda sessão e do integrations_list de sessão fora do projeto.
        pair.owner.register_http("projeto", &pair.mock.url());
        let resp = client()
            .patch(format!("http://{}/api/integrations/projeto", pair.owner.addr))
            .bearer_auth(OWNER)
            .json(&json!({"projects": ["/srv/app"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        rounds.borrow_and_update();
        pair.caller.state.fleet.refresh(&pair.caller.state).await;
        rounds.changed().await.unwrap();
        assert!(entry(&index(&pair.caller), "projeto@notebook").is_none(), "{:?}", index(&pair.caller));
        let mut mcp = McpClient::open(pair.caller.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let listed = structured(&mcp.call("integrations_list", json!({})).await);
        let listed = listed["integrations"].as_array().unwrap();
        assert!(entry(listed, "projeto@notebook").is_none(), "{listed:?}");

        // Dona fora do ar: segue na lista, marcada.
        write_peers(&pair.peers, &[("notebook", closed_port().await)]);
        pair.caller.state.fleet.refresh(&pair.caller.state).await;
        index_until(&pair.caller, &mut rounds, |items| entry(items, "gmail@notebook").is_some_and(|e| e["state"] == "offline")).await;
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_index_empty_without_integrations() {
    tokio::time::timeout(LIMIT, async {
        let scene = SceneBuilder::new().build().await;
        let mut rounds = agent_index::subscribe();
        scene.state.fleet.refresh(&scene.state).await;
        index_until(&scene, &mut rounds, <[Value]>::is_empty).await;
        let me = who_am_i(&scene).await;
        assert!(me.get("integrations").is_none(), "{me}");
    })
    .await
    .expect("prazo do teste");
}
