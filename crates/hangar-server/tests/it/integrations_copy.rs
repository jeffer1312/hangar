//! Cópia de uma integração para outra máquina do dono com o mesmo login (C4) e a sincronia do token entre as
//! cópias (C5): a cópia chega, espera a máquina desligada, recusa o que o destino não aceita e, quando qualquer uma
//! renova, as outras ficam com o token novo.
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use serde_json::{Value, json};

use crate::fake::{OWNER, client};
use crate::integrations_remote_caller::{closed_port, write_peers};
use crate::mcp_integrations::{FakeSlackApi, McpClient, SceneBuilder, TestScene, login_slack_app, pane_key, structured};

const LIMIT: Duration = Duration::from_secs(60);
const SLACK: &str = "slack-app";

/// A dona ("dona", `notebook` no peers.json do destino) e o destino ("destino", `desk` no da dona), os dois com o
/// mesmo Slack de mentira.
struct Machines {
    dona: TestScene,
    destino: TestScene,
    slack: std::sync::Arc<FakeSlackApi>,
    dona_peers: PathBuf,
    destino_peers: PathBuf,
    /// Caminhos que a terceira máquina do dono, fora do grupo de login, recebeu.
    outsider: Seen,
    outsider_url: String,
    _outsider_task: tokio::task::JoinHandle<()>,
    _peers_dir: tempfile::TempDir,
}

type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

/// Máquina do dono sem cópia nenhuma: anota cada pedido e não conhece as rotas de integração.
async fn outsider() -> (String, Seen, tokio::task::JoinHandle<()>) {
    let seen: Seen = Default::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let json_type = || [(axum::http::header::CONTENT_TYPE, "application/json")];
    let log = seen.clone();
    let app = Router::new()
        .route("/api/peers/identificador", get(move || async move { (json_type(), r#"{"id": "terceira"}"#) }))
        .fallback(move |uri: axum::http::Uri| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(uri.path().to_owned());
                (axum::http::StatusCode::NOT_FOUND, json_type(), r#"{"detail": "Not Found"}"#)
            }
        });
    (url, seen, tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }))
}

fn token_calls(seen: &Seen) -> Vec<String> {
    seen.lock().unwrap().iter().filter(|path| path.contains("token-") || path.ends_with("/import")).cloned().collect()
}

async fn machines() -> Machines {
    let (slack_base, slack) = FakeSlackApi::start().await;
    let peers_dir = tempfile::tempdir().unwrap();
    let dona_peers = peers_dir.path().join("dona.json");
    let destino_peers = peers_dir.path().join("destino.json");
    let dona = SceneBuilder::new().slack_api_base(&slack_base).peers(dona_peers.clone()).build().await;
    dona.state.set_server_id("dona".into());
    let destino = SceneBuilder::new().slack_api_base(&slack_base).peers(destino_peers.clone()).build().await;
    destino.state.set_server_id("destino".into());
    let (outsider_url, outsider, outsider_task) = outsider().await;
    write_peers(&dona_peers, &[("desk", format!("http://{}", destino.addr)), ("outra", outsider_url.clone())]);
    write_peers(&destino_peers, &[("notebook", format!("http://{}", dona.addr)), ("outra", outsider_url.clone())]);
    dona.state.fleet.refresh(&dona.state).await;
    destino.state.fleet.refresh(&destino.state).await;
    Machines {
        dona,
        destino,
        slack,
        dona_peers,
        destino_peers,
        outsider,
        outsider_url,
        _outsider_task: outsider_task,
        _peers_dir: peers_dir,
    }
}

async fn send(scene: &TestScene, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut req = client().request(method, format!("http://{}{path}", scene.addr)).bearer_auth(OWNER);
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, serde_json::from_str(&resp.text().await.unwrap()).unwrap_or(Value::Null))
}

async fn copy(scene: &TestScene, id: &str, to: &[&str]) -> (u16, Value) {
    send(scene, reqwest::Method::POST, &format!("/api/integrations/{id}/copy"), Some(json!({"to": to}))).await
}

fn outcome(body: &Value, server_id: &str) -> String {
    let results = body["results"].as_array().unwrap_or_else(|| panic!("{body}"));
    let item = results.iter().find(|r| r["server_id"] == server_id).unwrap_or_else(|| panic!("{body}"));
    item["status"].as_str().unwrap().to_owned()
}

/// (token, geração) gravados numa máquina.
async fn token(scene: &TestScene, id: &str) -> Option<(String, Option<(u64, String)>)> {
    let secrets = scene.state.integrations.secrets.get(id).await.unwrap()?;
    let oauth = secrets.oauth?;
    let generation = oauth.generation.as_ref().map(|g| (g.n, g.server_id.clone()));
    Some((oauth.access_token.as_str().to_owned(), generation))
}

fn group(scene: &TestScene, id: &str) -> Option<String> {
    scene.state.integrations.registry.get(id).unwrap().and_then(|cfg| cfg.login_group)
}

/// Espera as voltas de envio da dona até `check` valer; o prazo do teste corta o que nunca acontece.
async fn eventually<F, Fut>(dona: &TestScene, what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let mut rounds = dona.state.integrations.sync.rounds.subscribe();
    while !check().await {
        rounds.changed().await.unwrap_or_else(|_| panic!("não aconteceu: {what}"));
    }
}

fn remote_ids(machines: &Value, server_id: &str) -> Vec<String> {
    let machine = machines.as_array().unwrap().iter().find(|m| m["server_id"] == server_id).unwrap_or_else(|| panic!("{machines}"));
    machine["integrations"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str().map(str::to_owned)).collect()
}

async fn view(scene: &TestScene, id: &str) -> Value {
    let (_, list) = send(scene, reqwest::Method::GET, "/api/integrations", None).await;
    list["integrations"].as_array().unwrap().iter().find(|i| i["id"] == id).cloned().unwrap_or_else(|| panic!("{list}"))
}

/// Entra de novo no Slack de mentira (o mesmo `xoxp-1` de sempre).
async fn relogin(scene: &TestScene) {
    let start = format!("/api/integrations/{SLACK}/oauth/start");
    let (status, started) = send(scene, reqwest::Method::POST, &start, Some(json!({"origin_client": "mobile"}))).await;
    assert_eq!(status, 200, "{started}");
    let url = started["authorize_url"].as_str().unwrap();
    let state = form_urlencoded::parse(url.split_once('?').unwrap().1.as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).unwrap();
    let query = form_urlencoded::Serializer::new(String::new()).append_pair("code", "slack-code").append_pair("state", &state).finish();
    let resp = client()
        .get(format!("http://{}/api/integrations/oauth/callback?{query}", scene.addr))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// Grava direto o token de uma máquina, com a geração dada.
async fn set_token(scene: &TestScene, access: &'static str, n: u64, server: &'static str) {
    scene
        .state
        .integrations
        .secrets
        .update_with(SLACK, move |slot| {
            let oauth = slot.as_mut().and_then(|s| s.oauth.as_mut()).expect("login gravado");
            oauth.access_token = zeroize::Zeroizing::new(access.to_owned());
            oauth.generation = Some(hangar_integrations::TokenGeneration { n, server_id: server.to_owned() });
            Ok(())
        })
        .await
        .unwrap();
}

fn register(scene: &TestScene, id: &str, url: &str) {
    scene.register_http(id, url);
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_online_shares_the_login_and_hides_the_duplicate() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        register(&m.dona, "so-la", "https://mcp.example.com/mcp");

        let (status, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!((status, outcome(&body, "destino").as_str()), (200, "copied"), "{body}");
        let shared = group(&m.dona, SLACK).expect("a cópia põe a integração num grupo de login");
        assert_eq!(group(&m.destino, SLACK).as_deref(), Some(shared.as_str()));
        assert_eq!(token(&m.destino, SLACK).await, Some(("xoxp-1".into(), Some((1, "dona".into())))));
        let members = |scene: &TestScene| scene.state.integrations.registry.get(SLACK).unwrap().unwrap().login_members;
        assert_eq!((members(&m.dona), members(&m.destino)), (vec!["destino".to_owned(), "dona".to_owned()], vec!["destino".to_owned(), "dona".to_owned()]));
        let (_, list) = send(&m.destino, reqwest::Method::GET, "/api/integrations", None).await;
        let copied = list["integrations"].as_array().unwrap().iter().find(|i| i["id"] == SLACK).cloned().unwrap();
        assert_eq!(copied["status"], "ready", "{copied}");

        // A mesma conta não aparece duas vezes: daqui e por repasse da outra máquina.
        m.destino.state.fleet.refresh(&m.destino.state).await;
        m.dona.state.fleet.refresh(&m.dona.state).await;
        let (_, remote) = send(&m.destino, reqwest::Method::GET, "/api/integrations/remote", None).await;
        assert_eq!(remote_ids(&remote, "dona"), ["so-la"], "{remote}");
        let (_, remote) = send(&m.dona, reqwest::Method::GET, "/api/integrations/remote", None).await;
        assert!(!remote_ids(&remote, "destino").contains(&SLACK.to_owned()), "{remote}");
        let mut mcp = McpClient::open(m.destino.addr, &[("x-hangar-key", &pane_key("s1"))]).await;
        let listed = structured(&mcp.call("integrations_list", json!({})).await);
        let ids: Vec<&str> = listed["integrations"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
        assert!(ids.contains(&SLACK) && ids.contains(&"so-la@notebook") && !ids.contains(&"slack-app@notebook"), "{listed}");

        // Renovou na dona: o destino fica com o token novo, da geração seguinte.
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        eventually(&m.dona, "o token renovado chega à cópia", || async {
            token(&m.destino, SLACK).await == Some(("xoxp-2".into(), Some((2, "dona".into()))))
        })
        .await;
        assert!(token_calls(&m.outsider).is_empty(), "máquina fora do grupo recebeu: {:?}", token_calls(&m.outsider));
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_waits_for_a_machine_that_is_off() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let destino_url = format!("http://{}", m.destino.addr);
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;

        // Membro desligado: a renovação espera; e a cópia nova também.
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        let pending = m.dona.state.hangar_dir.join("integrations/pending-sync.json");
        eventually(&m.dona, "a renovação espera a máquina", || async {
            std::fs::read_to_string(&pending).is_ok_and(|text| text.contains("\"token\""))
        })
        .await;
        let (status, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!((status, outcome(&body, "destino").as_str()), (200, "queued"), "{body}");
        let text = std::fs::read_to_string(&pending).unwrap();
        assert!(text.contains("\"copy\""), "{text}");
        assert!(!text.contains("xoxp") && !text.contains("xoxe"), "a fila em disco não guarda token: {text}");
        assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some("xoxp-1"));
        assert!(m.destino.state.integrations.registry.get("mail").unwrap().is_none());

        write_peers(&m.dona_peers, &[("desk", destino_url)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        eventually(&m.dona, "o token e a cópia chegam quando a máquina volta", || async {
            token(&m.destino, SLACK).await.is_some_and(|(token, _)| token == "xoxp-2")
                && m.destino.state.integrations.registry.get("mail").unwrap().is_some()
        })
        .await;
        eventually(&m.dona, "a fila esvazia", || async {
            std::fs::read_to_string(&pending).is_ok_and(|text| !text.contains("destino"))
        })
        .await;
        assert_eq!(group(&m.destino, "mail"), group(&m.dona, "mail"));
        // O resultado da cópia que esperou a máquina fica na integração.
        let copies = view(&m.dona, "mail").await["copies"].clone();
        assert_eq!((&copies[0]["server_id"], &copies[0]["status"]), (&json!("destino"), &json!("copied")), "{copies}");
        assert!(copies[0]["at"].as_str().is_some_and(|at| at.ends_with('Z')), "{copies}");
    })
    .await
    .expect("prazo do teste");
}

/// Hangar de antes da cópia: responde quem é e não conhece as rotas novas de integração.
async fn old_hangar() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let json_type = || [(axum::http::header::CONTENT_TYPE, "application/json")];
    let app = Router::new()
        .route("/api/peers/identificador", get(move || async move { (json_type(), r#"{"id": "antiga"}"#) }))
        .route(
            "/api/integrations/{*rest}",
            axum::routing::any(move || async move {
                (axum::http::StatusCode::METHOD_NOT_ALLOWED, json_type(), r#"{"detail": {"code": "method_not_allowed", "params": {}, "msg": "método não aceito nesta rota"}}"#)
            }),
        )
        .fallback(move || async move { (axum::http::StatusCode::NOT_FOUND, json_type(), r#"{"detail": "Not Found"}"#) });
    (url, tokio::spawn(async move { axum::serve(listener, app).await.unwrap() }))
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_refuses_what_the_other_machine_cannot_take() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        register(&m.destino, "mail", "https://outro.example.com/mcp");
        register(&m.dona, "local", "http://127.0.0.1:9/mcp");
        let (old_url, old_task) = old_hangar().await;
        write_peers(&m.dona_peers, &[("desk", format!("http://{}", m.destino.addr)), ("velho", old_url)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;

        let (status, body) = copy(&m.dona, "mail", &["destino", "antiga"]).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(outcome(&body, "destino"), "conflict", "{body}");
        assert_eq!(outcome(&body, "antiga"), "old_version", "{body}");
        let copies = view(&m.dona, "mail").await["copies"].clone();
        let statuses: Vec<(&str, &str)> =
            copies.as_array().unwrap().iter().map(|c| (c["server_id"].as_str().unwrap(), c["status"].as_str().unwrap())).collect();
        assert_eq!(statuses, [("antiga", "old_version"), ("destino", "conflict")], "{copies}");
        let kept = m.destino.state.integrations.registry.get("mail").unwrap().unwrap();
        assert!(kept.login_group.is_none(), "a integração do destino fica como estava");
        // A edição devolve a integração com as cópias, como a lista.
        let (status, body) = send(&m.dona, reqwest::Method::PATCH, "/api/integrations/mail", Some(json!({"pinned": true}))).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["integration"]["copies"], copies, "{body}");

        let (status, body) = copy(&m.dona, "local", &["destino"]).await;
        assert_eq!((status, outcome(&body, "destino").as_str()), (200, "local_only"), "{body}");
        assert!(m.destino.state.integrations.registry.get("local").unwrap().is_none());

        let (status, body) = copy(&m.dona, "mail", &["ninguem"]).await;
        assert_eq!((status, &body["detail"]["code"]), (404, &json!("integration_machine_unknown")), "{body}");
        old_task.abort();
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_token_sync_takes_only_a_newer_generation() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let shared = group(&m.dona, SLACK).unwrap();

        let sync = |access: &str, n: u64, server: &str, login_group: &str| {
            json!({"login_group": login_group, "oauth": {"access_token": access, "generation": {"n": n, "server_id": server}}})
        };
        let path = format!("/api/integrations/{SLACK}/token-sync");
        for (access, n, server, accepted, kept) in [
            ("velho", 1, "dona", false, "xoxp-1"),
            ("t-a", 2, "a-outra", true, "t-a"),
            // Duas renovações da mesma geração: vence a da máquina maior, em toda cópia.
            ("t-b", 2, "b-outra", true, "t-b"),
            ("t-a", 2, "a-outra", false, "t-b"),
        ] {
            let (status, body) = send(&m.destino, reqwest::Method::PUT, &path, Some(sync(access, n, server, &shared))).await;
            assert_eq!((status, &body["accepted"]), (200, &json!(accepted)), "{access}: {body}");
            assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some(kept), "{access}");
        }
        // Token de outra configuração (outro endereço, escopo ou cliente) não entra, por mais nova que seja a geração.
        let mut other_config = sync("de-outra-config", 9, "z", &shared);
        other_config["oauth"]["config_fingerprint"] = json!(vec![1u8; 32]);
        let (status, body) = send(&m.destino, reqwest::Method::PUT, &path, Some(other_config)).await;
        assert_eq!((status, &body["accepted"]), (200, &json!(false)), "{body}");
        assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some("t-b"));
        let (status, body) = send(&m.destino, reqwest::Method::PUT, &path, Some(sync("x", 9, "z", "outro-grupo"))).await;
        assert_eq!((status, &body["detail"]["code"]), (409, &json!("integration_conflict")), "{body}");
        // Acesso já vencido sem refresh para renovar não entra.
        let mut dead = sync("morto", 9, "z", &shared);
        dead["oauth"]["expires_at"] = json!(1.0);
        let (status, body) = send(&m.destino, reqwest::Method::PUT, &path, Some(dead)).await;
        assert_eq!((status, &body["accepted"]), (200, &json!(false)), "{body}");
        assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some("t-b"));

        let latest = format!("/api/integrations/{SLACK}/token-latest?group={shared}&for=dona");
        let (status, body) = send(&m.destino, reqwest::Method::GET, &latest, None).await;
        assert_eq!((status, &body["oauth"]["access_token"]), (200, &json!("t-b")), "{body}");
        // Máquina que só usa por repasse sabe o grupo, mas não é do login: não leva o token.
        let outsider = format!("/api/integrations/{SLACK}/token-latest?group={shared}&for=terceira");
        let (status, body) = send(&m.destino, reqwest::Method::GET, &outsider, None).await;
        assert_eq!((status, &body["detail"]["code"]), (403, &json!("integration_not_member")), "{body}");
        assert!(body["oauth"].is_null(), "{body}");
        let (status, body) = send(&m.destino, reqwest::Method::GET, &format!("/api/integrations/{SLACK}/token-latest?group=outro&for=dona"), None).await;
        assert_eq!((status, &body["detail"]["code"]), (409, &json!("integration_conflict")), "{body}");
        let (status, _) = send(&m.destino, reqwest::Method::GET, "/api/integrations/nada/token-latest?group=outro&for=dona", None).await;
        assert_eq!(status, 404);
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_stale_copy_fetches_the_newest_token_before_giving_up() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");

        // A dona renova sem alcançar o destino; o refresh antigo do destino deixa de valer no provedor.
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some("xoxp-1"));
        m.slack.fail_refresh("invalid_refresh_token");

        assert_eq!(m.destino.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        assert_eq!(token(&m.destino, SLACK).await, Some(("xoxp-2".into(), Some((2, "dona".into())))));
        let stored = m.destino.state.integrations.secrets.get(SLACK).await.unwrap().unwrap();
        assert!(!stored.oauth.unwrap().auth_expired, "não pede login de novo");
        assert!(token_calls(&m.outsider).is_empty(), "perguntou a quem não é do grupo: {:?}", token_calls(&m.outsider));
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_here_asks_the_owner_and_fails_clearly_when_it_is_off() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let here = |id: &str| json!({"server_id": "dona", "id": id});

        let (status, body) = send(&m.destino, reqwest::Method::POST, "/api/integrations/remote/copy-here", Some(here(SLACK))).await;
        assert_eq!((status, &body["status"]), (200, &json!("copied")), "{body}");
        assert_eq!(token(&m.destino, SLACK).await.map(|(t, _)| t).as_deref(), Some("xoxp-1"));

        write_peers(&m.destino_peers, &[("notebook", closed_port().await)]);
        m.destino.state.fleet.refresh(&m.destino.state).await;
        let (status, body) = send(&m.destino, reqwest::Method::POST, "/api/integrations/remote/copy-here", Some(here("outra"))).await;
        assert_eq!((status, &body["detail"]["code"]), (503, &json!("integration_owner_offline")), "{body}");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_new_login_on_a_lagging_machine_wins() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");

        // Com a outra ligada, o login novo passa da geração dela.
        set_token(&m.destino, "xoxp-velho", 50, "destino").await;
        relogin(&m.dona).await;
        eventually(&m.dona, "o login novo chega à outra cópia", || async {
            token(&m.destino, SLACK).await == Some(("xoxp-1".into(), Some((51, "dona".into()))))
        })
        .await;

        // Sem ver a outra, o login novo fica de geração menor; quando o provedor recusa a outra, ela fica com ele.
        set_token(&m.destino, "xoxp-velho", 80, "destino").await;
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        relogin(&m.dona).await;
        assert_eq!(token(&m.dona, SLACK).await, Some(("xoxp-1".into(), Some((52, "dona".into())))));
        m.slack.fail_refresh("invalid_refresh_token");
        assert_eq!(m.destino.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-1");
        assert_eq!(token(&m.destino, SLACK).await, Some(("xoxp-1".into(), Some((52, "dona".into())))));
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_says_when_the_queue_is_unreadable_and_delivers_past_a_bad_item() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        let destino_url = format!("http://{}", m.destino.addr);
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        let pending = m.dona.state.hangar_dir.join("integrations/pending-sync.json");
        std::fs::create_dir_all(pending.parent().unwrap()).unwrap();

        // Fila que não se lê: a cópia não diz que ficou esperando, e o arquivo fica como estava.
        std::fs::write(&pending, "[torto").unwrap();
        let (status, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!((status, outcome(&body, "destino").as_str()), (200, "failed"), "{body}");
        assert!(body["results"][0]["message"].as_str().is_some_and(|msg| msg.contains("pending-sync.json")), "{body}");
        assert_eq!(std::fs::read_to_string(&pending).unwrap(), "[torto");

        // Consertada com um item que esta versão não lê: os outros saem, e ele continua lá.
        let odd = json!({"server_id": "destino", "id": "agenda", "kind": "formato_novo"});
        std::fs::write(&pending, json!([odd]).to_string()).unwrap();
        let (_, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "queued", "{body}");
        write_peers(&m.dona_peers, &[("desk", destino_url)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        eventually(&m.dona, "a cópia chega e só o item ilegível fica na fila", || async {
            m.destino.state.integrations.registry.get("mail").unwrap().is_some()
                && std::fs::read(&pending).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()) == Some(json!([odd]))
        })
        .await;
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_keeps_the_waiting_token_of_an_unreadable_integration() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let destino_url = format!("http://{}", m.destino.addr);
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        let pending = m.dona.state.hangar_dir.join("integrations/pending-sync.json");
        eventually(&m.dona, "o token espera a máquina", || async {
            std::fs::read_to_string(&pending).is_ok_and(|text| text.contains("\"token\""))
        })
        .await;
        let (_, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "queued", "{body}");

        // A volta que entrega a cópia passa também pelo token: a entrada ilegível não o tira da fila.
        let catalog = m.dona.state.integrations.registry.path().to_owned();
        let set_transport = |transport: Value| {
            let mut file: Value = serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
            let entry = file["integrations"].as_array_mut().unwrap().iter_mut().find(|entry| entry["id"] == SLACK).unwrap();
            let before = std::mem::replace(&mut entry["transport"], transport);
            std::fs::write(&catalog, file.to_string()).unwrap();
            before
        };
        let good = set_transport(json!({"kind": "formato_novo"}));
        write_peers(&m.dona_peers, &[("desk", destino_url)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        eventually(&m.dona, "a cópia sai da fila", || async {
            std::fs::read_to_string(&pending).is_ok_and(|text| !text.contains("\"copy\""))
        })
        .await;
        assert!(std::fs::read_to_string(&pending).unwrap().contains("\"token\""));

        // A volta que acha outra entregando pula: cada conferência pede uma nova.
        set_transport(good);
        eventually(&m.dona, "o token chega depois do conserto", || async {
            m.dona.state.fleet.refresh(&m.dona.state).await;
            token(&m.destino, SLACK).await.is_some_and(|(token, _)| token == "xoxp-2")
        })
        .await;
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_keeps_a_member_until_peers_json_surely_drops_it() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let in_group = |scene: &TestScene| {
            scene.state.integrations.registry.get(SLACK).unwrap().unwrap().login_members.contains(&"destino".to_owned())
        };
        let pending = m.dona.state.hangar_dir.join("integrations/pending-sync.json");
        let destino_url = format!("http://{}", m.destino.addr);

        // Apelido trocado com a máquina desligada: a frota não sabe quem é "desk2". O membro fica e o token espera.
        write_peers(&m.dona_peers, &[("desk2", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        eventually(&m.dona, "o token espera ou o membro sai", || async {
            !in_group(&m.dona) || std::fs::read_to_string(&pending).is_ok_and(|text| text.contains("\"destino\""))
        })
        .await;
        assert!(in_group(&m.dona), "membro vivo saiu do grupo só porque a frota não o identificou");

        // Volta com o apelido novo e recebe o que esperava.
        write_peers(&m.dona_peers, &[("desk2", destino_url)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        eventually(&m.dona, "o token chega pelo apelido novo", || async {
            token(&m.destino, SLACK).await.is_some_and(|(token, _)| token == "xoxp-2")
        })
        .await;

        // Fora do peers.json daqui, com a outra máquina dele identificada: sai do grupo.
        write_peers(&m.dona_peers, &[("outra", m.outsider_url.clone())]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap();
        eventually(&m.dona, "o membro que saiu do peers.json sai do grupo", || async { !in_group(&m.dona) }).await;
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_import_keeps_the_project_folder_and_says_why_it_refuses() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        let slug = hangar_projects::slug("/home/dono/web ui");
        let projects = Some(json!({"projects": ["/home/dono/hangar", slug]}));
        let (status, body) = send(&m.dona, reqwest::Method::PATCH, "/api/integrations/mail", projects).await;
        assert_eq!(status, 200, "{body}");
        let (_, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let copied = m.destino.state.integrations.registry.get("mail").unwrap().unwrap();
        let mut projects = copied.projects.clone();
        projects.sort();
        assert_eq!(projects, ["hangar", "web-ui"], "o caminho e o slug da origem viram o nome da pasta");

        // Recusa que não é tipo nem preset desconhecido chega com o motivo, não como versão antiga.
        let mut config = serde_json::to_value(m.dona.state.integrations.registry.get("mail").unwrap().unwrap()).unwrap();
        config["id"] = json!("shared");
        let (status, body) = send(&m.destino, reqwest::Method::PUT, "/api/integrations/import", Some(json!({"config": config}))).await;
        assert_eq!((status, &body["detail"]["code"]), (422, &json!("integration_import_invalid")), "{body}");
        assert!(body["detail"]["msg"].as_str().is_some_and(|msg| !msg.is_empty()), "{body}");
    })
    .await
    .expect("prazo do teste");
}

/// Grava direto o vencimento do token de uma máquina.
async fn expire_token(scene: &TestScene, access: &'static str) {
    scene
        .state
        .integrations
        .secrets
        .update_with(SLACK, move |slot| {
            let oauth = slot.as_mut().and_then(|s| s.oauth.as_mut()).expect("login gravado");
            oauth.access_token = zeroize::Zeroizing::new(access.to_owned());
            oauth.expires_at = Some(1.0);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_expired_token_from_a_copy_is_renewed_not_handed_back() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");

        // A dona renova sem alcançar o destino, e o acesso dela vence antes de o destino precisar.
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        assert_eq!(m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        expire_token(&m.dona, "xoxp-vencido").await;

        // O destino adota o da dona (geração 2, com refresh) e renova com ele, em vez de devolver o vencido.
        assert_eq!(m.destino.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap(), "xoxp-2");
        assert_eq!(token(&m.destino, SLACK).await, Some(("xoxp-2".into(), Some((3, "destino".into())))));
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_deleted_copies_leave_no_trace() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        register(&m.dona, "mail", "https://mcp.example.com/mcp");
        let (_, body) = copy(&m.dona, "mail", &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let pending = m.dona.state.hangar_dir.join("integrations/pending-sync.json");
        write_peers(&m.dona_peers, &[("desk", closed_port().await)]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        register(&m.dona, "doc", "https://mcp.example.com/doc");
        let (_, body) = copy(&m.dona, "doc", &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "queued", "{body}");

        // Apaga e recria com o mesmo id: a tela não diz mais que o destino tem cópia, e nada espera na fila.
        for id in ["mail", "doc"] {
            let (status, body) = send(&m.dona, reqwest::Method::DELETE, &format!("/api/integrations/{id}"), None).await;
            assert_eq!(status, 200, "{body}");
            register(&m.dona, id, "https://mcp.example.com/mcp");
            let item = view(&m.dona, id).await;
            assert!(item["copies"].as_array().is_none_or(Vec::is_empty), "{item}");
        }
        let queue = std::fs::read_to_string(&pending).unwrap();
        assert!(!queue.contains("\"doc\""), "{queue}");

        // O destino apaga a cópia dele: o próximo token que a dona leva tira o destino do grupo e do registro.
        write_peers(&m.dona_peers, &[("desk", format!("http://{}", m.destino.addr))]);
        m.dona.state.fleet.refresh(&m.dona.state).await;
        login_slack_app(m.dona.addr).await;
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");
        let (status, body) = send(&m.destino, reqwest::Method::DELETE, &format!("/api/integrations/{SLACK}"), None).await;
        assert_eq!(status, 200, "{body}");
        m.dona.state.integrations.oauth.refresh_access_token(SLACK).await.unwrap();
        let members = || m.dona.state.integrations.registry.get(SLACK).unwrap().unwrap().login_members;
        eventually(&m.dona, "o destino sai do grupo de login", || async { !members().contains(&"destino".to_owned()) }).await;
        let item = view(&m.dona, SLACK).await;
        assert!(item["copies"].as_array().is_none_or(Vec::is_empty), "{item}");
    })
    .await
    .expect("prazo do teste");
}

#[tokio::test(flavor = "multi_thread")]
async fn integrations_copy_token_saved_before_generations_still_reaches_the_copy() {
    tokio::time::timeout(LIMIT, async {
        let m = machines().await;
        login_slack_app(m.dona.addr).await;
        // Login de antes da geração existir.
        m.dona
            .state
            .integrations
            .secrets
            .update_with(SLACK, |slot| {
                slot.as_mut().and_then(|s| s.oauth.as_mut()).expect("login gravado").generation = None;
                Ok(())
            })
            .await
            .unwrap();
        let (_, body) = copy(&m.dona, SLACK, &["destino"]).await;
        assert_eq!(outcome(&body, "destino"), "copied", "{body}");

        // A lista final de membros vai pelo token-sync, que agora sai com a geração 0 desta máquina.
        eventually(&m.dona, "o token sem geração chega à cópia", || async {
            token(&m.destino, SLACK).await == Some(("xoxp-1".into(), Some((0, "dona".into()))))
        })
        .await;
    })
    .await
    .expect("prazo do teste");
}
