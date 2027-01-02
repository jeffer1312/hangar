//! Um app de fora pela entrada do Connect: descoberta, cadastro, aprovação com código, credencial, tools e o corte do acesso.
#![cfg(unix)]
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hangar_outside_apps::Service;
use serde_json::{Value, json};

use crate::connect_port::{free_port, wait_up};
use crate::fake::{OWNER, client, config, spawn_fake, spawn_state_for};

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const BACK: &str = "https://muse.ai/cb";

struct Rig { main: SocketAddr, connect: SocketAddr, apps: Arc<Service>, _dir: tempfile::TempDir }

impl Rig {
    async fn new() -> Self {
        let dir = crate::physical_tempdir();
        let (python, _) = spawn_fake().await;
        let mut state = hangar_server::routes::AppState::new(config("127.0.0.1"));
        state.hangar_dir = dir.path().join(".hangar");
        let apps = Arc::new(Service::new(file(dir.path())));
        state.outside_apps = apps.clone();
        let connect = free_port();
        state.connect = Some(connect);
        let main = spawn_state_for(&python, state).await;
        wait_up(connect).await;
        Self { main, connect, apps, _dir: dir }
    }

    fn url(&self, path: &str) -> String { format!("http://{}{path}", self.connect) }

    async fn owner(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = client().request(method, format!("http://{}{path}", self.main)).bearer_auth(OWNER);
        if let Some(body) = body { request = request.header("content-type", "application/json").body(body.to_string()); }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), serde_json::from_str(&response.text().await.unwrap()).unwrap_or_default())
    }

    async fn register(&self) -> String {
        let response = client().post(self.url("/mcp/apps/register")).header("content-type", "application/json")
            .body(json!({"client_name": "muse-agent", "redirect_uris": [BACK]}).to_string()).send().await.unwrap();
        assert_eq!(response.status(), 201);
        json_of(response).await["client_id"].as_str().unwrap().to_owned()
    }

    async fn authorize(&self, client_id: &str) -> reqwest::Response {
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs([("response_type", "code"), ("client_id", client_id), ("redirect_uri", BACK),
            ("state", "s1"), ("code_challenge", CHALLENGE), ("code_challenge_method", "S256")]).finish();
        client().get(self.url(&format!("/mcp/apps/authorize?{query}"))).send().await.unwrap()
    }

    async fn token(&self, fields: &[(&str, &str)]) -> (u16, Value) {
        let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
        let response = client().post(self.url("/mcp/apps/token")).header("content-type", "application/x-www-form-urlencoded").body(body).send().await.unwrap();
        (response.status().as_u16(), json_of(response).await)
    }

    /// O caminho inteiro, até a credencial.
    async fn linked(&self) -> String {
        self.apps.open_window("muse", "tela").unwrap();
        let client_id = self.register().await;
        let html = self.authorize(&client_id).await.text().await.unwrap();
        let ticket = html.split("data-ticket=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        let (_, view) = self.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
        let request = &view["requests"][0];
        assert_eq!(request["name"], "Muse");
        assert!(html.contains(&format!("aria-label=\"{}\"", request["code"].as_str().unwrap())), "a página e o Hangar mostram o mesmo código");
        let decided = self.owner(reqwest::Method::POST, &format!("/api/outside-apps/requests/{}", request["id"].as_str().unwrap()), Some(json!({"decision": "allow"}))).await;
        assert_eq!(decided.0, 200);
        let answer = json_of(client().get(self.url(&format!("/mcp/apps/authorize/status?ticket={ticket}"))).send().await.unwrap()).await;
        let back = reqwest::Url::parse(answer["url"].as_str().unwrap()).unwrap();
        let given = |name: &str| back.query_pairs().find(|(key, _)| key == name).unwrap().1.into_owned();
        assert_eq!((answer["state"].as_str(), given("state").as_str()), (Some("go"), "s1"));
        let (status, tokens) = self.token(&[("grant_type", "authorization_code"), ("code", &given("code")), ("client_id", &client_id), ("redirect_uri", BACK),
            ("code_verifier", VERIFIER)]).await;
        assert_eq!((status, tokens["token_type"].as_str()), (200, Some("Bearer")));
        tokens["access_token"].as_str().unwrap().to_owned()
    }

    async fn mcp(&self, token: Option<&str>, body: Value) -> reqwest::Response {
        let mut request = client().post(self.url("/mcp/apps")).header("content-type", "application/json").header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18").header("origin", "https://muse.ai").header("x-hangar-session", "alheia");
        if let Some(token) = token { request = request.bearer_auth(token); }
        request.body(body.to_string()).send().await.unwrap()
    }

    async fn call(&self, token: &str, tool: &str, arguments: Value) -> Value {
        let response = self.mcp(Some(token), json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})).await;
        assert_eq!(response.status(), 200);
        rpc(&response.text().await.unwrap())
    }
}

fn file(dir: &Path) -> std::path::PathBuf { dir.join("outside-apps.json") }

async fn json_of(response: reqwest::Response) -> Value { serde_json::from_str(&response.text().await.unwrap()).unwrap() }

/// A mensagem JSON-RPC, direta ou dentro do fluxo de eventos.
fn rpc(raw: &str) -> Value {
    raw.lines().filter_map(|line| line.strip_prefix("data:")).chain([raw]).find_map(|text| serde_json::from_str::<Value>(text.trim()).ok().filter(|v| v["jsonrpc"] == "2.0"))
        .unwrap_or_else(|| panic!("sem resposta MCP: {raw}"))
}

#[tokio::test]
async fn an_app_finds_the_way_and_gets_only_its_own_credential() {
    let rig = Rig::new().await;
    let refused = rig.mcp(None, json!({})).await;
    assert_eq!(refused.status(), 401);
    let hint = refused.headers()["www-authenticate"].to_str().unwrap().to_owned();
    assert!(hint.contains("/.well-known/oauth-protected-resource/mcp/apps"), "{hint}");
    let resource = json_of(client().get(rig.url("/.well-known/oauth-protected-resource/mcp/apps")).send().await.unwrap()).await;
    assert!(resource["resource"].as_str().unwrap().ends_with("/mcp/apps"), "{resource}");
    let server = json_of(client().get(rig.url("/.well-known/oauth-authorization-server")).send().await.unwrap()).await;
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));

    let token = rig.linked().await;
    assert_ne!(token, OWNER);
    let me = rig.call(&token, "who_am_i", json!({})).await;
    assert_eq!(me["result"]["structuredContent"]["name"], "app:muse", "{me}");
    // Nem a API do dono nem o MCP das sessões aceitam a credencial dele; e a do dono não abre a porta do app.
    for path in ["/api/sessions", "/api/outside-apps", "/mcp/"] {
        assert_eq!(client().get(rig.url(path)).bearer_auth(&token).send().await.unwrap().status(), 401, "{path}");
    }
    assert_eq!(rig.mcp(Some(OWNER), json!({})).await.status(), 401);
}

#[tokio::test]
async fn nobody_reaches_the_approval_with_the_screen_closed() {
    let rig = Rig::new().await;
    let client_id = rig.register().await;
    assert_eq!(rig.authorize(&client_id).await.status(), 403);
    let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
    assert_eq!(view["requests"], json!([]));
    // A porta do dono não serve o caminho dos apps.
    let inside = client().get(format!("http://{}/.well-known/oauth-authorization-server", rig.main)).send().await.unwrap();
    assert_eq!(inside.status(), 404);
}

#[tokio::test]
async fn the_app_sees_the_tools_of_a_session_minus_the_ones_about_itself() {
    let rig = Rig::new().await;
    let token = rig.linked().await;
    let listed = rpc(&rig.mcp(Some(&token), json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await.text().await.unwrap());
    let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for name in ["new_session", "send", "sessions", "session_read", "scheduled_tasks", "integration_call", "session_wait", "app_inbox"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    for name in ["vault_exec", "request_secret", "notify_owner", "child_status"] { assert!(!names.contains(&name), "{name}"); }
    let refused = rig.call(&token, "vault_exec", json!({})).await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
}

#[tokio::test]
async fn a_note_waits_for_the_app_and_disconnecting_cuts_it_off() {
    let rig = Rig::new().await;
    let token = rig.linked().await;
    let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
    let id = view["apps"][0]["id"].as_str().unwrap().to_owned();
    let left = rig.owner(reqwest::Method::POST, &format!("/api/outside-apps/{id}/notes"), Some(json!({"text": "posta a novidade"}))).await;
    assert_eq!(left.0, 200);
    let inbox = rig.call(&token, "app_inbox", json!({})).await;
    assert_eq!(inbox["result"]["structuredContent"]["notes"][0]["text"], "posta a novidade", "{inbox}");
    let again = rig.call(&token, "app_inbox", json!({})).await;
    assert_eq!(again["result"]["structuredContent"]["notes"], json!([]));

    assert_eq!(rig.owner(reqwest::Method::DELETE, &format!("/api/outside-apps/{id}"), None).await.0, 200);
    assert_eq!(rig.mcp(Some(&token), json!({})).await.status(), 401);
}

#[tokio::test]
async fn the_owner_reads_what_the_app_did_and_a_loop_is_held() {
    let rig = Rig::new().await;
    let token = rig.linked().await;
    rig.call(&token, "send", json!({"alvo": "nao-existe", "texto": "conteudo"})).await;
    rig.call(&token, "hangar_help", json!({})).await;
    let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
    let path = format!("/api/outside-apps/{}/history", view["apps"][0]["id"].as_str().unwrap());
    let (status, history) = rig.owner(reqwest::Method::GET, &path, None).await;
    assert_eq!((status, history["more"].as_bool(), history["items"].as_array().map(Vec::len)), (200, Some(false), Some(1)), "{history}");
    let sent = &history["items"][0];
    assert_eq!((&sent["action"], &sent["target"], &sent["ok"]), (&json!("sent"), &json!("nao-existe"), &json!(false)));
    assert!(!history.to_string().contains("conteudo"), "o texto da mensagem não entra");

    let id = view["apps"][0]["id"].as_str().unwrap();
    while rig.apps.pace(id, Some(hangar_outside_apps::Action::Opened)).is_ok() {}
    let held = rig.call(&token, "new_session", json!({"nome": "mais-uma", "cwd": ""})).await;
    assert!(held["result"]["content"][0]["text"].as_str().unwrap().starts_with("outside_app_paused"), "{held}");
    let (_, history) = rig.owner(reqwest::Method::GET, &path, None).await;
    assert_eq!(history["items"][0]["action"], "paused");
}

#[tokio::test]
async fn the_wait_for_changes_returns_when_something_changes() {
    let rig = Rig::new().await;
    let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
    let path = format!("/api/outside-apps?since={}", view["rev"]);
    let (changed, ()) = tokio::join!(tokio::time::timeout(Duration::from_secs(60), rig.owner(reqwest::Method::GET, &path, None)), async {
        rig.apps.open_window("grok", "tela").unwrap();
    });
    let changed = changed.expect("a espera não voltou").1;
    assert_eq!((changed["window"]["kind"].as_str(), changed["window"]["stage"].as_str()), (Some("grok"), Some("waiting")));
}

#[tokio::test]
async fn a_screen_closes_only_the_window_it_opened() {
    let rig = Rig::new().await;
    rig.apps.open_window("muse", "celular").unwrap();
    for (id, kept) in [("pc", true), ("celular", false)] {
        assert_eq!(rig.owner(reqwest::Method::DELETE, &format!("/api/outside-apps/window/{id}"), None).await.0, 200);
        let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
        assert_eq!(view["window"].is_object(), kept, "{id}: {view}");
    }
}

#[tokio::test]
async fn a_note_from_another_machine_says_who_sent_it() {
    let rig = Rig::new().await;
    let token = rig.linked().await;
    let (_, view) = rig.owner(reqwest::Method::GET, "/api/outside-apps", None).await;
    let path = format!("/api/outside-apps/{}/notes", view["apps"][0]["id"].as_str().unwrap());
    assert_eq!(rig.owner(reqwest::Method::POST, &path, Some(json!({"text": "ficou pronto", "from": "casa::api"}))).await.0, 200);
    let inbox = rig.call(&token, "app_inbox", json!({})).await;
    assert_eq!(inbox["result"]["structuredContent"]["notes"][0]["from"], "casa::api", "{inbox}");
}
