//! O proxy do modelo auxiliar do Jev: repassa ao provedor com a chave gravada, soma o `usage` (JSON e
//! streaming) e só aceita a senha interna derivada do token do servidor.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use tower::ServiceExt;

use hangar_server::accounts::AccountService;
use hangar_server::accounts::environment::AccountEnvironment;
use hangar_server::routes::{AppState, router};

use crate::fake::OWNER;

const KEY: &str = "chave-do-provedor-123456";
const PROXY: &str = "/api/jev/aux/proxy/chat/completions";

/// Provedor falso de chat completions: guarda o `authorization` de cada pedido e responde com `usage`.
struct Provider {
    addr: SocketAddr,
    auth: Arc<Mutex<Vec<String>>>,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Provider {
    async fn start() -> Self {
        let auth = Arc::new(Mutex::new(Vec::new()));
        let seen = auth.clone();
        let app = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |headers: HeaderMap, body: String| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned());
                let asked: Value = serde_json::from_str(&body).unwrap();
                if asked["stream"] == true {
                    let sse = concat!(
                        "data: {\"model\":\"m-stream\",\"choices\":[{\"delta\":{\"content\":\"oi\"}}]}\n\n",
                        "data: {\"model\":\"m-stream\",\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\n",
                        "data: [DONE]\n\n",
                    );
                    ([("content-type", "text/event-stream")], sse).into_response()
                } else {
                    let reply = json!({"model": "m-json", "choices": [{"message": {"content": "ok"}}],
                        "usage": {"prompt_tokens": 100, "completion_tokens": 10,
                            "prompt_tokens_details": {"cached_tokens": 40, "cache_write_tokens": 5}}});
                    ([("content-type", "application/json")], reply.to_string()).into_response()
                }
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            axum::serve(listener, app).with_graceful_shutdown(async { let _ = stopped.await; }).await.unwrap();
        });
        Self { addr, auth, stop, task }
    }

    fn seen(&self) -> Vec<String> {
        self.auth.lock().unwrap().clone()
    }

    async fn close(self) {
        let _ = self.stop.send(());
        self.task.await.unwrap();
    }
}

struct Scene {
    _root: tempfile::TempDir,
    home: PathBuf,
    app: axum::Router,
}

impl Scene {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let mut state = AppState::new(crate::fake::config("127.0.0.1"));
        state.accounts = AccountService::new(AccountEnvironment::from_map(BTreeMap::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("USERPROFILE".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ])));
        Self { _root: root, home, app: router(Arc::new(state)) }
    }

    fn aux(&self, provider: &Provider, key: &str) {
        let config = json!({"jev_aux_mode": "api", "jev_aux_base_url": format!("http://{}/v1", provider.addr),
            "jev_aux_api_key": key, "jev_aux_modelo": "m"});
        std::fs::write(self.home.join(".claude/runtime-config.json"), config.to_string()).unwrap();
    }

    async fn call(&self, method: &str, uri: &str, token: &str, body: Option<Value>) -> (u16, Vec<u8>) {
        let mut request = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        request.extensions_mut().insert(ConnectInfo::<SocketAddr>("127.0.0.1:1234".parse().unwrap()));
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        (status, to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec())
    }

    async fn usage(&self) -> Value {
        let (status, body) = self.call("GET", "/api/jev/aux/uso", OWNER, None).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        serde_json::from_slice(&body).unwrap()
    }
}

fn password() -> String {
    hangar_jev_aux_usage::proxy_token(OWNER)
}

#[tokio::test]
async fn the_proxy_forwards_with_the_saved_key_and_sums_json_and_stream_usage() {
    let provider = Provider::start().await;
    let s = Scene::new();
    s.aux(&provider, KEY);

    let (status, body) = s.call("POST", PROXY, &password(), Some(json!({"model": "m", "messages": []}))).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let reply: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "ok", "a resposta do provedor volta inteira");
    let (status, body) = s.call("POST", PROXY, &password(), Some(json!({"model": "m", "stream": true, "messages": []}))).await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains("[DONE]"), "o stream passa até o fim");
    assert_eq!(provider.seen(), [format!("Bearer {KEY}"), format!("Bearer {KEY}")], "o provedor recebe a chave gravada, não a senha");

    let usage = s.usage().await;
    assert_eq!(usage["chave_mascara"], hangar_jev_aux_usage::mask(KEY));
    assert!(usage["inicio_contagem"].as_u64().unwrap() > 0);
    assert_eq!(usage["modelos"], json!({
        "m-json": {"entrada": 100, "saida": 10, "cache_escrita": 5, "cache_leitura": 40},
        "m-stream": {"entrada": 7, "saida": 2, "cache_escrita": 0, "cache_leitura": 0},
    }));
    assert!(!usage.to_string().contains(KEY), "a chave nunca sai inteira");

    s.aux(&provider, "outra-chave-de-exemplo-99");
    let usage = s.usage().await;
    assert_eq!(usage["modelos"], json!({}), "trocar a chave zera a soma");
    assert_eq!(usage["chave_mascara"], hangar_jev_aux_usage::mask("outra-chave-de-exemplo-99"));
    provider.close().await;
}

#[tokio::test]
async fn the_proxy_refuses_anything_but_the_internal_password() {
    let provider = Provider::start().await;
    let s = Scene::new();
    s.aux(&provider, KEY);
    for token in [OWNER, KEY, ""] {
        let (status, _) = s.call("POST", PROXY, token, Some(json!({"model": "m", "messages": []}))).await;
        assert_eq!(status, 401, "{token:?}");
    }
    assert!(provider.seen().is_empty(), "pedido recusado não chega ao provedor");
    let (status, _) = s.call("GET", "/api/jev/aux/uso", &password(), None).await;
    assert_ne!(status, 200, "a senha do proxy não lê o total: só o dono");
    provider.close().await;
}

#[tokio::test]
async fn an_unreadable_config_keeps_the_total_and_refuses_so_the_session_helps() {
    let provider = Provider::start().await;
    let s = Scene::new();
    s.aux(&provider, KEY);
    let (status, _) = s.call("POST", PROXY, &password(), Some(json!({"model": "m", "messages": []}))).await;
    assert_eq!(status, 200);
    let before = s.usage().await;

    std::fs::write(s.home.join(".claude/runtime-config.json"), "{quebrado").unwrap();
    let (status, _) = s.call("GET", "/api/jev/aux/uso", OWNER, None).await;
    assert_eq!(status, 409, "sem saber a chave, não lê: a leitura zeraria a soma");
    let (status, _) = s.call("POST", PROXY, &password(), Some(json!({"model": "m", "messages": []}))).await;
    assert_eq!(status, 403, "recusa que o hangar-preview devolve à sessão");

    std::fs::write(s.home.join(".claude/runtime-config.json"), json!({"jev_aux_mode": "session",
        "jev_aux_base_url": format!("http://{}/v1", provider.addr), "jev_aux_api_key": KEY}).to_string()).unwrap();
    let (status, _) = s.call("POST", PROXY, &password(), Some(json!({"model": "m", "messages": []}))).await;
    assert_eq!(status, 403, "ajuda pela sessão depois de a sessão abrir: recusa, não erro");

    s.aux(&provider, KEY);
    assert_eq!(s.usage().await, before, "a soma da chave continua a mesma");
    assert_eq!(provider.seen().len(), 1, "nenhuma recusa chegou ao provedor");
    provider.close().await;
}
