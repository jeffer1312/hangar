use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::future::BoxFuture;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::builtin::{AUTH_EXPIRED_CODE, BuiltinApi, BuiltinAuth, SlackFileError, slack_server, spawn};
use crate::client::{ClientError, TokenRefresher};

struct Reply {
    status: StatusCode,
    retry_after: Option<&'static str>,
    body: Value,
}

struct Recorded {
    method: String,
    authorization: String,
    form: Vec<(String, String)>,
}

#[derive(Default)]
struct DoubleState {
    replies: Mutex<VecDeque<Reply>>,
    recorded: Mutex<Vec<Recorded>>,
    arrived: tokio::sync::Notify,
}

/// Dublê HTTP da Web API do Slack: responde na ordem enfileirada e grava cada pedido.
struct SlackDouble {
    base: String,
    state: Arc<DoubleState>,
    server: tokio::task::JoinHandle<()>,
}

impl SlackDouble {
    async fn start(replies: Vec<Reply>) -> Self {
        let state = Arc::new(DoubleState { replies: Mutex::new(replies.into()), ..Default::default() });
        let app = Router::new()
            .route("/api/{method}", post(answer))
            .route("/files/{name}", get(download))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("porta livre no loopback");
        let address = listener.local_addr().expect("endereço do dublê");
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("dublê do Slack atende");
        });
        Self { base: format!("http://{address}/api"), state, server }
    }

    /// Espera o dublê receber `count` pedidos, com teto só para o caso de travar.
    async fn wait_requests(&self, count: usize) {
        let arrived = async {
            while self.state.recorded.lock().expect("trava do dublê").len() < count {
                self.state.arrived.notified().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), arrived)
            .await
            .expect("o dublê recebe os pedidos esperados");
    }

    fn recorded(&self) -> Vec<Recorded> {
        std::mem::take(&mut *self.state.recorded.lock().expect("trava do dublê"))
    }
}

impl Drop for SlackDouble {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn answer(
    State(state): State<Arc<DoubleState>>,
    Path(method): Path<String>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let form = form_urlencoded::parse(body.as_bytes()).into_owned().collect();
    state.recorded.lock().expect("trava do dublê").push(Recorded { method, authorization, form });
    state.arrived.notify_one();
    let reply = state.replies.lock().expect("trava do dublê").pop_front().expect("pedido além do esperado");
    let mut response =
        (reply.status, [(header::CONTENT_TYPE, "application/json")], reply.body.to_string()).into_response();
    if let Some(seconds) = reply.retry_after {
        response.headers_mut().insert(header::RETRY_AFTER, seconds.parse().expect("cabeçalho válido"));
    }
    response
}

/// O arquivo do dublê: `foto.png` com o token certo, a página de login, ou o redirecionamento para fora do Slack.
async fn download(Path(name): Path<String>, headers: HeaderMap) -> Response {
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or_default();
    // Só o token renovado baixa este; o "negado" recusa qualquer um.
    let wanted = if name == "renovado.png" { "Bearer xoxp-renovado" } else { "Bearer xoxp-atual" };
    if token != wanted || name == "negado" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match name.as_str() {
        "renovado.png" => ([(header::CONTENT_TYPE, "image/png")], PHOTO.to_vec()).into_response(),
        // Sem Content-Length: o teto só se vê enquanto chega.
        "sem-tamanho" => {
            let chunks = (0..4).map(|_| Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![0u8; 512])));
            axum::body::Body::from_stream(futures_util::stream::iter(chunks)).into_response()
        }
        "foto.png" => ([(header::CONTENT_TYPE, "image/png")], PHOTO.to_vec()).into_response(),
        "login" => ([(header::CONTENT_TYPE, "text/html")], "<html>entrar</html>").into_response(),
        _ => (StatusCode::FOUND, [(header::LOCATION, "http://fora.invalid/roubo")]).into_response(),
    }
}

const PHOTO: &[u8] = b"\x89PNG-foto";

fn ok(body: Value) -> Reply {
    Reply { status: StatusCode::OK, retry_after: None, body }
}

/// Renovador de teste: conta as chamadas, só devolve o token quando a porta tem licença e grava os tokens
/// recusados de vez.
struct TestRefresher {
    calls: AtomicUsize,
    token: &'static str,
    gate: Semaphore,
    rejected: Mutex<Vec<String>>,
}

impl TestRefresher {
    fn new(token: &'static str) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            token,
            gate: Semaphore::new(Semaphore::MAX_PERMITS),
            rejected: Mutex::default(),
        })
    }

    fn held() -> Arc<Self> {
        Arc::new(Self { calls: AtomicUsize::new(0), token: "xoxp-renovado", gate: Semaphore::new(0), rejected: Mutex::default() })
    }

    fn rejected(&self) -> Vec<String> {
        self.rejected.lock().expect("trava do renovador").clone()
    }
}

impl TokenRefresher for TestRefresher {
    fn refresh<'a>(&'a self, integration_id: &'a str) -> BoxFuture<'a, Result<String, ClientError>> {
        assert_eq!(integration_id, "slack-1");
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            self.gate.acquire().await.expect("porta do renovador aberta").forget();
            Ok(self.token.to_owned())
        })
    }

    fn mark_rejected<'a>(&'a self, integration_id: &'a str, access_token: &'a str) -> BoxFuture<'a, ()> {
        assert_eq!(integration_id, "slack-1");
        self.rejected.lock().expect("trava do renovador").push(access_token.to_owned());
        Box::pin(async {})
    }
}

async fn connect(double: &SlackDouble, refresher: Option<Arc<dyn TokenRefresher>>) -> RunningService<RoleClient, ()> {
    let auth = BuiltinAuth {
        integration_id: "slack-1".to_owned(),
        access_token: Zeroizing::new("xoxp-atual".to_owned()),
        refresher,
    };
    let stream = spawn(slack_server(&BuiltinApi::with_slack_base(double.base.clone()), auth));
    ().serve(stream).await.expect("cliente MCP abre a sessão com o servidor em memória")
}

/// Renovador que sempre falha com o erro dado.
struct FailingRefresher(ClientError);

impl TokenRefresher for FailingRefresher {
    fn refresh<'a>(&'a self, _integration_id: &'a str) -> BoxFuture<'a, Result<String, ClientError>> {
        Box::pin(async { Err(self.0.clone()) })
    }
}

/// Chama a ferramenta e devolve (é erro, texto).
async fn call(client: &RunningService<RoleClient, ()>, tool: &'static str, args: Value) -> (bool, String) {
    let args = args.as_object().cloned().expect("argumentos em objeto");
    let result = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .expect("chamada MCP responde");
    let text = result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|text| text.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    (result.is_error.unwrap_or(false), text)
}

/// Chama a ferramenta esperando o erro MCP de login caído e devolve a mensagem.
async fn call_lost_login(client: &RunningService<RoleClient, ()>, tool: &'static str, args: Value) -> String {
    let args = args.as_object().cloned().expect("argumentos em objeto");
    let error = client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .expect_err("login caído vira erro MCP");
    match error {
        rmcp::ServiceError::McpError(data) => {
            assert_eq!(data.code, AUTH_EXPIRED_CODE);
            data.message.into_owned()
        }
        other => panic!("esperava erro MCP de login caído: {other}"),
    }
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("saída da ferramenta em JSON")
}

fn form_value<'a>(request: &'a Recorded, key: &str) -> Option<&'a str> {
    request.form.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn lists_five_read_tools_and_send_message_as_write() {
    let double = SlackDouble::start(vec![]).await;
    let client = connect(&double, None).await;

    let tools = client.list_all_tools().await.expect("lista de ferramentas");
    let mut hints: Vec<(String, Option<bool>)> = tools
        .iter()
        .map(|tool| (tool.name.to_string(), tool.annotations.as_ref().and_then(|a| a.read_only_hint)))
        .collect();
    hints.sort();

    assert_eq!(
        hints,
        vec![
            ("channel_history".to_owned(), Some(true)),
            ("list_channels".to_owned(), Some(true)),
            ("search_messages".to_owned(), Some(true)),
            ("send_message".to_owned(), Some(false)),
            ("thread_replies".to_owned(), Some(true)),
            ("user_info".to_owned(), Some(true)),
        ]
    );
}

#[tokio::test]
async fn search_messages_shapes_the_real_slack_response() {
    let double = SlackDouble::start(vec![ok(json!({
        "ok": true,
        "query": "deploy in:#geral",
        "messages": {
            "total": 41,
            "paging": { "count": 20, "total": 41, "page": 1, "pages": 3 },
            "matches": [{
                "iid": "x",
                "channel": { "id": "C123", "name": "geral", "is_private": false, "is_im": false, "is_mpim": false },
                "type": "message",
                "user": "U42",
                "username": "contato",
                "ts": "1734264000.000100",
                "text": "deploy feito",
                "permalink": "https://hangarteste.slack.com/archives/C123/p1734264000000100",
                "files": [{ "id": "F9", "name": "print.png", "mimetype": "image/png", "filetype": "png", "size": 2048,
                            "url_private": "https://files.slack.com/files-pri/T1-F9/print.png" }]
            }]
        }
    }))])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(&client, "search_messages", json!({ "query": "deploy in:#geral", "count": 500 })).await;

    assert!(!is_error, "{text}");
    let out = parse(&text);
    assert_eq!(out["total"], 41);
    assert_eq!(out["page"], 1);
    assert_eq!(out["pages"], 3);
    let found = &out["matches"][0];
    assert_eq!(found["channel"]["id"], "C123");
    assert_eq!(found["channel"]["name"], "geral");
    assert_eq!(found["user"], "U42");
    assert_eq!(found["username"], "contato");
    assert_eq!(found["text"], "deploy feito");
    assert_eq!(found["ts"], "1734264000.000100");
    assert_eq!(found["date"], "2024-12-15T12:00:00Z");
    assert_eq!(found["permalink"], "https://hangarteste.slack.com/archives/C123/p1734264000000100");
    assert_eq!(found["files"], json!([{ "id": "F9", "name": "print.png", "mimetype": "image/png", "filetype": "png", "size": 2048 }]),
        "o anexo vem curto, sem o endereço privado");

    let requests = double.recorded();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "search.messages");
    assert_eq!(requests[0].authorization, "Bearer xoxp-atual");
    assert_eq!(form_value(&requests[0], "query"), Some("deploy in:#geral"));
    assert_eq!(form_value(&requests[0], "count"), Some("100"));
}

#[tokio::test]
async fn channel_history_returns_messages_cursor_and_the_slack_cut() {
    let double = SlackDouble::start(vec![ok(json!({
        "ok": true,
        "messages": [
            { "type": "message", "user": "U42", "ts": "1765800000.000200", "text": "oi", "team": "T1",
              "thread_ts": "1765800000.000200", "reply_count": 2,
              "files": [{ "id": "F1", "name": "audio_message.m4a", "mimetype": "audio/mp4", "filetype": "m4a", "size": 9000,
                          "url_private_download": "https://files.slack.com/files-pri/T1-F1/download/audio_message.m4a" }] },
            { "type": "message", "user": "U7", "ts": "1734264000.000100", "text": "antes", "team": "T1" }
        ],
        "has_more": true,
        "response_metadata": { "next_cursor": "bmV4dF90czoxNzM0" }
    }))])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) =
        call(&client, "channel_history", json!({ "channel": "C123", "cursor": "abc", "oldest": "1734000000" })).await;

    assert!(!is_error, "{text}");
    let out = parse(&text);
    assert_eq!(out["messages"][0]["user"], "U42");
    assert_eq!(out["messages"][0]["text"], "oi");
    assert_eq!(out["messages"][0]["date"], "2025-12-15T12:00:00Z");
    assert_eq!(out["messages"][0]["reply_count"], 2);
    assert_eq!(out["messages"][0]["files"][0], json!({ "id": "F1", "name": "audio_message.m4a", "mimetype": "audio/mp4", "filetype": "m4a", "size": 9000 }));
    assert!(out["messages"][1].get("files").is_none(), "mensagem sem anexo não ganha lista vazia");
    assert_eq!(out["messages"][1]["ts"], "1734264000.000100");
    assert_eq!(out["has_more"], true);
    assert_eq!(out["next_cursor"], "bmV4dF90czoxNzM0");
    assert!(out["note"].as_str().is_some_and(|note| note.contains("15")), "{text}");

    let requests = double.recorded();
    assert_eq!(requests[0].method, "conversations.history");
    assert_eq!(form_value(&requests[0], "channel"), Some("C123"));
    assert_eq!(form_value(&requests[0], "cursor"), Some("abc"));
    assert_eq!(form_value(&requests[0], "oldest"), Some("1734000000"));
}

#[tokio::test]
async fn thread_replies_without_more_pages_has_no_cursor() {
    let double = SlackDouble::start(vec![ok(json!({
        "ok": true,
        "messages": [{ "user": "U42", "ts": "1765800000.000200", "text": "pergunta", "thread_ts": "1765800000.000200",
                       "files": [{ "id": "F2", "name": "tela.jpg", "mimetype": "image/jpeg", "filetype": "jpg", "size": 300 }] }],
        "has_more": false,
        "response_metadata": { "next_cursor": "" }
    }))])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(&client, "thread_replies", json!({ "channel": "C123", "ts": "1765800000.000200" })).await;

    assert!(!is_error, "{text}");
    let out = parse(&text);
    assert_eq!(out["messages"][0]["text"], "pergunta");
    assert_eq!(out["messages"][0]["files"][0]["id"], "F2");
    assert_eq!(out["next_cursor"], Value::Null);
    let requests = double.recorded();
    assert_eq!(requests[0].method, "conversations.replies");
    assert_eq!(form_value(&requests[0], "ts"), Some("1765800000.000200"));
}

#[tokio::test]
async fn list_channels_and_user_info_keep_the_short_fields() {
    let double = SlackDouble::start(vec![
        ok(json!({
            "ok": true,
            "channels": [{ "id": "C123", "name": "geral", "is_private": false, "is_archived": false,
                           "is_member": true, "is_im": false, "is_mpim": false, "num_members": 4,
                           "purpose": { "value": "tudo" }, "topic": { "value": "" } }],
            "response_metadata": { "next_cursor": "" }
        })),
        ok(json!({
            "ok": true,
            "user": { "id": "U42", "name": "contato", "real_name": "Contato Teste", "deleted": false,
                      "is_bot": false, "tz": "America/Sao_Paulo",
                      "profile": { "display_name": "contato", "real_name": "Contato Teste", "title": "" } }
        })),
    ])
    .await;
    let client = connect(&double, None).await;

    let (_, channels) = call(&client, "list_channels", json!({})).await;
    let (_, user) = call(&client, "user_info", json!({ "user": "U42" })).await;

    let channels = parse(&channels);
    assert_eq!(channels["channels"][0]["id"], "C123");
    assert_eq!(channels["channels"][0]["name"], "geral");
    assert_eq!(channels["channels"][0]["is_private"], false);
    assert_eq!(channels["channels"][0]["num_members"], 4);
    assert_eq!(channels["channels"][0]["is_member"], true);
    let user = parse(&user);
    assert_eq!(user["id"], "U42");
    assert_eq!(user["name"], "contato");
    assert_eq!(user["real_name"], "Contato Teste");
    assert_eq!(user["display_name"], "contato");
    let requests = double.recorded();
    assert_eq!(form_value(&requests[0], "types"), Some("public_channel,private_channel"));
    assert_eq!(form_value(&requests[0], "limit"), Some("1000"));
    assert_eq!(form_value(&requests[0], "exclude_archived"), Some("true"));
    assert_eq!(form_value(&requests[1], "user"), Some("U42"));
}

#[tokio::test]
async fn send_message_posts_in_the_thread_and_returns_channel_and_ts() {
    let double = SlackDouble::start(vec![ok(json!({
        "ok": true, "channel": "C123", "ts": "1765800000.000300",
        "message": { "user": "U42", "text": "feito", "ts": "1765800000.000300" }
    }))])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(
        &client,
        "send_message",
        json!({ "channel": "C123", "text": "feito", "thread_ts": "1765800000.000200" }),
    )
    .await;

    assert!(!is_error, "{text}");
    let out = parse(&text);
    assert_eq!(out["channel"], "C123");
    assert_eq!(out["ts"], "1765800000.000300");
    let requests = double.recorded();
    assert_eq!(requests[0].method, "chat.postMessage");
    assert_eq!(form_value(&requests[0], "text"), Some("feito"));
    assert_eq!(form_value(&requests[0], "thread_ts"), Some("1765800000.000200"));
}

#[tokio::test]
async fn slack_ok_false_becomes_a_tool_error_with_the_slack_code() {
    let double = SlackDouble::start(vec![ok(json!({ "ok": false, "error": "channel_not_found" }))]).await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(&client, "channel_history", json!({ "channel": "C999" })).await;

    assert!(is_error);
    assert!(text.contains("channel_not_found"), "{text}");
}

#[tokio::test]
async fn rate_limit_reports_retry_after_without_retrying() {
    let double = SlackDouble::start(vec![Reply {
        status: StatusCode::TOO_MANY_REQUESTS,
        retry_after: Some("30"),
        body: json!({ "ok": false, "error": "ratelimited" }),
    }])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(&client, "search_messages", json!({ "query": "x" })).await;

    assert!(is_error);
    assert!(text.contains("429") && text.contains("30"), "{text}");
    assert_eq!(double.recorded().len(), 1);
}

#[tokio::test]
async fn invalid_auth_renews_the_token_once_and_repeats() {
    let double = SlackDouble::start(vec![
        ok(json!({ "ok": false, "error": "invalid_auth" })),
        ok(json!({ "ok": true, "user": { "id": "U42", "name": "contato" } })),
        ok(json!({ "ok": true, "user": { "id": "U42", "name": "contato" } })),
    ])
    .await;
    let refresher = TestRefresher::new("xoxp-renovado");
    let client = connect(&double, Some(refresher.clone())).await;

    let (is_error, text) = call(&client, "user_info", json!({ "user": "U42" })).await;
    let (_, _) = call(&client, "user_info", json!({ "user": "U42" })).await;

    assert!(!is_error, "{text}");
    assert_eq!(parse(&text)["id"], "U42");
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);
    let authorizations: Vec<String> = double.recorded().into_iter().map(|request| request.authorization).collect();
    assert_eq!(authorizations, ["Bearer xoxp-atual", "Bearer xoxp-renovado", "Bearer xoxp-renovado"]);
}

#[tokio::test]
async fn token_refused_after_renewal_is_an_error_without_a_second_renewal() {
    let double = SlackDouble::start(vec![
        ok(json!({ "ok": false, "error": "token_expired" })),
        ok(json!({ "ok": false, "error": "invalid_auth" })),
    ])
    .await;
    let refresher = TestRefresher::new("xoxp-renovado");
    let client = connect(&double, Some(refresher.clone())).await;

    let text = call_lost_login(&client, "user_info", json!({ "user": "U42" })).await;

    assert!(text.contains("invalid_auth"), "{text}");
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);
    assert_eq!(double.recorded().len(), 2);
    assert_eq!(refresher.rejected(), ["xoxp-renovado"], "marca expirado o token que o Slack recusou por último");
}

#[tokio::test]
async fn revoked_token_marks_the_login_expired_and_a_passing_failure_does_not() {
    let double = SlackDouble::start(vec![
        Reply { status: StatusCode::TOO_MANY_REQUESTS, retry_after: Some("30"), body: json!({ "ok": false, "error": "ratelimited" }) },
        ok(json!({ "ok": false, "error": "internal_error" })),
        ok(json!({ "ok": false, "error": "channel_not_found" })),
        ok(json!({ "ok": false, "error": "token_revoked" })),
    ])
    .await;
    let refresher = TestRefresher::new("xoxp-renovado");
    let client = connect(&double, Some(refresher.clone())).await;

    for _ in 0..3 {
        let (is_error, text) = call(&client, "channel_history", json!({ "channel": "C1" })).await;
        assert!(is_error, "{text}");
    }
    assert!(refresher.rejected().is_empty(), "falha de passagem ou de pedido não derruba o login");

    let text = call_lost_login(&client, "channel_history", json!({ "channel": "C1" })).await;
    assert!(text.contains("token_revoked"), "{text}");
    assert_eq!(refresher.rejected(), ["xoxp-atual"]);
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 0, "token revogado não gasta renovação");
}

#[tokio::test]
async fn account_tells_a_passing_failure_from_a_provider_refusal() {
    for (reply, passing) in [
        (Reply { status: StatusCode::TOO_MANY_REQUESTS, retry_after: None, body: json!({ "ok": false }) }, true),
        (Reply { status: StatusCode::BAD_GATEWAY, retry_after: None, body: json!({}) }, true),
        (ok(json!({ "ok": false, "error": "service_unavailable" })), true),
        (ok(json!({ "ok": false, "error": "missing_scope" })), false),
    ] {
        let double = SlackDouble::start(vec![reply]).await;
        let auth = BuiltinAuth {
            integration_id: "slack-1".to_owned(),
            access_token: Zeroizing::new("xoxp-atual".to_owned()),
            refresher: None,
        };

        let error = slack_server(&BuiltinApi::with_slack_base(double.base.clone()), auth)
            .account()
            .await
            .expect_err("auth.test falha");

        assert_eq!(matches!(error, ClientError::Transport(_)), passing, "{error:?}");
        assert_eq!(matches!(error, ClientError::Protocol(_)), !passing, "{error:?}");
    }
}

#[tokio::test]
async fn parallel_calls_with_a_refused_token_renew_only_once() {
    let user = json!({ "ok": true, "user": { "id": "U42", "name": "contato" } });
    let double = SlackDouble::start(vec![
        ok(json!({ "ok": false, "error": "token_expired" })),
        ok(json!({ "ok": false, "error": "token_expired" })),
        ok(user.clone()),
        ok(user),
    ])
    .await;
    let refresher = TestRefresher::held();
    let client = connect(&double, Some(refresher.clone())).await;

    let ((first_error, first), (second_error, second), ()) = tokio::join!(
        call(&client, "user_info", json!({ "user": "U42" })),
        call(&client, "user_info", json!({ "user": "U42" })),
        async {
            double.wait_requests(2).await;
            refresher.gate.add_permits(2);
        },
    );

    assert!(!first_error, "{first}");
    assert!(!second_error, "{second}");
    assert_eq!(refresher.calls.load(Ordering::SeqCst), 1);
    let authorizations: Vec<String> = double.recorded().into_iter().map(|request| request.authorization).collect();
    assert_eq!(&authorizations[2..], ["Bearer xoxp-renovado", "Bearer xoxp-renovado"]);
}

#[tokio::test]
async fn empty_renewed_token_is_a_renewal_failure() {
    let double = SlackDouble::start(vec![ok(json!({ "ok": false, "error": "invalid_auth" }))]).await;
    let refresher = TestRefresher::new("  ");
    let client = connect(&double, Some(refresher.clone())).await;

    let text = call_lost_login(&client, "user_info", json!({ "user": "U42" })).await;

    assert!(text.contains("renovação"), "{text}");
    assert_eq!(double.recorded().len(), 1);
}

#[tokio::test]
async fn list_channels_offers_only_public_and_private_channels() {
    let double = SlackDouble::start(vec![]).await;
    let client = connect(&double, None).await;

    let tools = client.list_all_tools().await.expect("lista de ferramentas");
    let list = tools.iter().find(|tool| tool.name == "list_channels").expect("list_channels na lista");
    let types = &list.input_schema["properties"]["types"];

    assert_eq!(
        types["enum"],
        json!(["public_channel,private_channel", "public_channel", "private_channel"])
    );
    let description = format!("{} {}", list.description.as_deref().unwrap_or_default(), types["description"]);
    assert!(!description.contains("mpim"), "{description}");
}

#[tokio::test]
async fn network_failure_while_renewing_is_a_tool_error_not_a_lost_login() {
    let double = SlackDouble::start(vec![ok(json!({ "ok": false, "error": "invalid_auth" }))]).await;
    let refresher = Arc::new(FailingRefresher(ClientError::Transport("conexão recusada".into())));
    let client = connect(&double, Some(refresher)).await;

    let (is_error, text) = call(&client, "user_info", json!({ "user": "U42" })).await;

    assert!(is_error, "{text}");
    assert!(text.contains("conexão recusada"), "{text}");
}

#[tokio::test]
async fn account_tells_a_renewal_network_failure_from_a_lost_login() {
    for (refusal, lost_login) in [
        (ClientError::Transport("conexão recusada".into()), false),
        (ClientError::AuthExpired("invalid_refresh_token".into()), true),
        (ClientError::AuthRequired("sem refresh".into()), true),
    ] {
        let double = SlackDouble::start(vec![ok(json!({ "ok": false, "error": "invalid_auth" }))]).await;
        let auth = BuiltinAuth {
            integration_id: "slack-1".to_owned(),
            access_token: Zeroizing::new("xoxp-atual".to_owned()),
            refresher: Some(Arc::new(FailingRefresher(refusal))),
        };

        let error = slack_server(&BuiltinApi::with_slack_base(double.base.clone()), auth)
            .account()
            .await
            .expect_err("auth.test recusado e renovação falha");

        assert_eq!(matches!(error, ClientError::AuthExpired(_)), lost_login, "{error:?}");
        assert_eq!(matches!(error, ClientError::Transport(_)), !lost_login, "{error:?}");
    }
}

/// O servidor direto, sem MCP: o anexo não passa pela lista de ferramentas.
fn server(double: &SlackDouble) -> super::SlackServer {
    server_with(double, None)
}

fn server_with(double: &SlackDouble, refresher: Option<Arc<dyn TokenRefresher>>) -> super::SlackServer {
    let auth = BuiltinAuth { integration_id: "slack-1".to_owned(), access_token: Zeroizing::new("xoxp-atual".to_owned()), refresher };
    slack_server(&BuiltinApi::with_slack_base(double.base.clone()), auth)
}

/// A resposta do `files.info` com o endereço de download no dublê.
fn info(double: &SlackDouble, name: &str, size: u64, download: &str) -> Reply {
    let root = double.base.trim_end_matches("/api");
    ok(json!({ "ok": true, "file": { "id": "F1", "name": name, "mimetype": "image/png", "filetype": "png", "size": size,
        "url_private_download": format!("{root}/files/{download}") } }))
}

#[tokio::test]
async fn a_file_is_read_by_files_info_and_downloaded_with_the_token() {
    let double = SlackDouble::start(vec![]).await;
    double.state.replies.lock().expect("trava do dublê").push_back(info(&double, "foto.png", 10, "foto.png"));
    let file = server(&double).file(" F1 ", |meta| (meta.filetype == "png").then_some(1024)).await.expect("o anexo baixa");
    assert_eq!((file.meta.name.as_str(), file.data.as_slice()), ("foto.png", PHOTO));
    let requests = double.recorded();
    assert_eq!((requests[0].method.as_str(), form_value(&requests[0], "file")), ("files.info", Some("F1")));
}

#[tokio::test]
async fn a_file_off_the_kind_or_above_the_cap_is_not_downloaded() {
    let double = SlackDouble::start(vec![]).await;
    double.state.replies.lock().expect("trava do dublê").extend([info(&double, "foto.png", 10, "login"), info(&double, "foto.png", 4096, "login")]);
    let kind = server(&double).file("F1", |_| None).await.expect_err("tipo recusado");
    assert!(matches!(kind, SlackFileError::NotAccepted(ref meta) if meta.name == "foto.png"), "{kind:?}");
    let big = server(&double).file("F1", |_| Some(1024)).await.expect_err("acima do teto");
    assert!(matches!(big, SlackFileError::TooLarge { size: 4096, max: 1024 }), "{big:?}");
}

#[tokio::test]
async fn a_file_stays_inside_the_slack_domains() {
    let double = SlackDouble::start(vec![]).await;
    let outside = ok(json!({ "ok": true, "file": { "name": "foto.png", "filetype": "png", "size": 10, "url_private": "https://slack.com.fora.invalid/x" } }));
    double.state.replies.lock().expect("trava do dublê").extend([outside, info(&double, "foto.png", 10, "moved"), info(&double, "foto.png", 10, "login")]);
    let failed = |error: SlackFileError| match error { SlackFileError::Failed(text) => text, other => panic!("esperava falha: {other:?}") };
    let text = failed(server(&double).file("F1", |_| Some(1024)).await.expect_err("endereço fora do Slack"));
    assert!(text.contains("não é do Slack"), "{text}");
    let text = failed(server(&double).file("F1", |_| Some(1024)).await.expect_err("redirecionamento para fora"));
    assert!(text.contains("fora dos domínios"), "{text}");
    let text = failed(server(&double).file("F1", |_| Some(1024)).await.expect_err("página de login no lugar do arquivo"));
    assert!(text.contains("reconecte o Slack"), "{text}");
}

#[tokio::test]
async fn a_missing_scope_says_which_permission_and_how_to_get_it() {
    let double = SlackDouble::start(vec![ok(json!({ "ok": false, "error": "missing_scope", "needed": "files:read", "provided": "search:read" }))]).await;
    let error = server(&double).file("F1", |_| Some(1024)).await.expect_err("sem a permissão");
    let SlackFileError::Failed(text) = error else { panic!("falta de permissão não derruba o login: {error:?}") };
    assert!(text.contains("files:read") && text.contains("reconecte o Slack"), "{text}");
}

#[test]
fn only_https_slack_domains_or_the_api_origin_count_as_slack() {
    let url = |text: &str| reqwest::Url::parse(text).expect("endereço válido");
    let own = url("http://127.0.0.1:9/api");
    for good in ["https://files.slack.com/x", "https://slack.com/x", "https://a.slack-edge.com/x", "http://127.0.0.1:9/files/x"] {
        assert!(super::slack_url(&url(good), Some(&own)), "{good}");
    }
    for bad in ["http://files.slack.com/x", "https://evilslack.com/x", "https://slack.com.fora.invalid/x", "http://127.0.0.1:10/x"] {
        assert!(!super::slack_url(&url(bad), Some(&own)), "{bad}");
    }
}

#[tokio::test]
async fn a_refused_download_renews_the_token_once_and_then_drops_the_login() {
    let double = SlackDouble::start(vec![]).await;
    double.state.replies.lock().expect("trava do dublê").extend([info(&double, "foto.png", 10, "renovado.png"), info(&double, "foto.png", 10, "negado")]);
    let renewing = TestRefresher::new("xoxp-renovado");
    let file = server_with(&double, Some(renewing.clone())).file("F1", |_| Some(1024)).await.expect("baixa com o token renovado");
    assert_eq!(file.data, PHOTO);
    let refused = TestRefresher::new("xoxp-renovado");
    let error = server_with(&double, Some(refused.clone())).file("F1", |_| Some(1024)).await.expect_err("recusado também depois de renovar");
    assert!(matches!(error, SlackFileError::Login(ClientError::AuthExpired(_))), "{error:?}");
    assert_eq!(refused.rejected(), ["xoxp-renovado"], "o token recusado de vez fica marcado");
}

#[tokio::test]
async fn a_body_without_size_stops_at_the_cap_with_size_and_cap() {
    let double = SlackDouble::start(vec![]).await;
    double.state.replies.lock().expect("trava do dublê").push_back(info(&double, "foto.png", 0, "sem-tamanho"));
    let error = server(&double).file("F1", |_| Some(1000)).await.expect_err("passa do teto enquanto chega");
    assert!(matches!(error, SlackFileError::TooLarge { size: 1024, max: 1000 }), "{error:?}");
}

#[tokio::test]
async fn a_missing_or_hidden_file_says_so_without_downloading() {
    let double = SlackDouble::start(vec![
        ok(json!({ "ok": false, "error": "file_not_found" })),
        ok(json!({ "ok": false, "error": "file_deleted" })),
        ok(json!({ "ok": true, "file": { "name": "foto.png", "filetype": "png", "size": 10, "mode": "hidden_by_limit" } })),
    ]).await;
    for _ in 0..2 {
        let error = server(&double).file("F1", |_| Some(1024)).await.expect_err("sem o arquivo");
        assert!(matches!(error, SlackFileError::NotFound), "{error:?}");
    }
    let error = server(&double).file("F1", |_| Some(1024)).await.expect_err("escondido pelo plano");
    assert!(matches!(error, SlackFileError::Hidden), "{error:?}");
}

#[tokio::test]
async fn a_file_hidden_by_the_free_plan_is_marked_in_the_read() {
    let double = SlackDouble::start(vec![ok(json!({
        "ok": true,
        "messages": [{ "user": "U1", "ts": "1765800000.000200", "text": "print",
                       "files": [{ "id": "F3", "name": "antigo.png", "mode": "hidden_by_limit" }, { "id": "F4", "name": "novo.png" }] }],
        "has_more": false
    }))]).await;
    let client = connect(&double, None).await;
    let (_, text) = call(&client, "channel_history", json!({ "channel": "C1" })).await;
    let files = &parse(&text)["messages"][0]["files"];
    assert_eq!((files[0]["hidden"].clone(), files[1].get("hidden")), (json!(true), None));
}
