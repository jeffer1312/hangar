use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use futures_util::future::BoxFuture;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::builtin::{AUTH_EXPIRED_CODE, BuiltinApi, BuiltinAuth, slack_server, spawn};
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
        let app = Router::new().route("/api/{method}", post(answer)).with_state(state.clone());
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
                "permalink": "https://hangarteste.slack.com/archives/C123/p1734264000000100"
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
              "thread_ts": "1765800000.000200", "reply_count": 2 },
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
        "messages": [{ "user": "U42", "ts": "1765800000.000200", "text": "pergunta", "thread_ts": "1765800000.000200" }],
        "has_more": false,
        "response_metadata": { "next_cursor": "" }
    }))])
    .await;
    let client = connect(&double, None).await;

    let (is_error, text) = call(&client, "thread_replies", json!({ "channel": "C123", "ts": "1765800000.000200" })).await;

    assert!(!is_error, "{text}");
    let out = parse(&text);
    assert_eq!(out["messages"][0]["text"], "pergunta");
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
                           "is_im": false, "is_mpim": false, "num_members": 4,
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
