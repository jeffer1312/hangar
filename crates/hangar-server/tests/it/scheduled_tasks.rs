use std::sync::Arc;

use hangar_server::{
    accounts::{AccountService, environment::AccountEnvironment},
    routes::AppState,
};
use serde_json::{Value, json};

struct Fixture {
    _home: tempfile::TempDir,
    base: String,
    token: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    async fn start() -> Self {
        Self::surface(false).await
    }
    async fn surface(connect: bool) -> Self {
        Self::build(connect, None, false).await
    }
    /// Com a lista de sessões vazia, sem consultar o multiplexador da máquina.
    async fn without_sessions() -> Self {
        Self::build(false, None, true).await
    }
    /// Com sessões vivas no runtime e a conversa atual de cada uma dita pela descoberta.
    async fn with_runtime(runtime: Arc<hangar_server::runtime::gateway::RuntimeRegistry>, conversation: &'static str) -> Self {
        Self::build(false, Some((runtime, conversation)), false).await
    }
    async fn build(connect: bool, runtime: Option<(Arc<hangar_server::runtime::gateway::RuntimeRegistry>, &'static str)>, empty_list: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut state = crate::common::test_state(address, "fixture-internal", "fixture-owner");
        state.accounts = AccountService::new(AccountEnvironment::from_map(
            [
                ("HOME".into(), home.path().to_string_lossy().into_owned()),
                (
                    "USERPROFILE".into(),
                    home.path().to_string_lossy().into_owned(),
                ),
                // Só os agentes que o teste puser aqui: os CLIs da máquina não decidem o agente da tarefa.
                ("PATH".into(), home.path().join("bin").to_string_lossy().into_owned()),
                ("SHELL".into(), home.path().join("no-shell").to_string_lossy().into_owned()),
            ]
            .into(),
        ));
        if empty_list {
            state.list = crate::fake::empty_list(home.path());
        }
        if let Some((runtime, conversation)) = runtime {
            state.side.locate = Arc::new(CurrentConversation(conversation));
            assert!(state.state.runtime.set(runtime).is_ok());
        }
        let token = if connect {
            let store =
                hangar_server::connect::devices::Store::new(home.path().join("devices"), None);
            let token = store.enroll("proof-device").unwrap().1;
            state.connect_devices = Arc::new(store);
            token
        } else {
            "fixture-owner".into()
        };
        let router = hangar_server::routes::router(Arc::new(state));
        let task = if connect {
            tokio::spawn(async move {
                let router = router.layer(axum::middleware::map_request(
                    hangar_server::connect::gate::rewrite_peer,
                ));
                axum::serve(listener,router.into_make_service_with_connect_info::<hangar_server::connect::gate::ConnectConn>()).await.unwrap();
            })
        } else {
            tokio::spawn(async move {
                axum::serve(
                    listener,
                    router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
                )
                .await
                .unwrap();
            })
        };
        Self {
            _home: home,
            base: format!("http://{address}/api/scheduled-tasks"),
            token,
            task,
        }
    }
    async fn request(
        &self,
        method: reqwest::Method,
        suffix: &str,
        body: Option<Value>,
    ) -> reqwest::Response {
        let mut request = reqwest::Client::new()
            .request(method, format!("{}{suffix}", self.base))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        request.send().await.unwrap()
    }
    fn input(&self) -> Value {
        json!({"name":"Revisão","prompt":"Revise as mudanças.","enabled":true,"schedule":{"kind":"interval","minutes":10},"target":{"kind":"new","launch":{"cwd":self._home.path(),"provider":"claude"},"worktree":false}})
    }
    /// O pedido que não diz o agente.
    fn agentless(&self) -> Value {
        let mut input = self.input();
        input["target"]["launch"].as_object_mut().unwrap().remove("provider");
        input
    }
}
#[tokio::test]
async fn scheduled_routes_owner_contract_revision_and_pause() {
    let fixture = Fixture::start().await;
    let response = fixture.request(reqwest::Method::GET, "", None).await;
    assert_eq!(response.status(), 200);
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(body["tasks"], json!([]));
    assert!(
        body["timezone"]
            .as_str()
            .unwrap()
            .parse::<chrono_tz::Tz>()
            .is_ok()
    );
    let response = fixture
        .request(reqwest::Method::POST, "", Some(fixture.input()))
        .await;
    assert_eq!(response.status(), 201);
    let task: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(task["last_status"], "never");
    assert!(task.get("attempt").is_none());
    let id = task["id"].as_str().unwrap();
    let revision = task["revision"].as_u64().unwrap();
    // A edição traz só o que muda; o resto continua o gravado.
    let response = fixture
        .request(
            reqwest::Method::PUT,
            &format!("/{id}"),
            Some(json!({"prompt":"Revise de novo.","revision":revision})),
        )
        .await;
    assert_eq!(response.status(), 200);
    let edited: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!((edited["prompt"].as_str(), edited["name"].as_str()), (Some("Revise de novo."), Some("Revisão")));
    let revision = edited["revision"].as_u64().unwrap();
    let response = fixture
        .request(
            reqwest::Method::PATCH,
            &format!("/{id}/enabled"),
            Some(json!({"enabled":false,"revision":revision})),
        )
        .await;
    assert_eq!(response.status(), 200);
    let paused: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(paused["next_run_at"], Value::Null);
    assert_eq!(
        fixture
            .request(
                reqwest::Method::DELETE,
                &format!("/{id}?revision={revision}"),
                None
            )
            .await
            .status(),
        409
    );
    assert_eq!(
        fixture
            .request(
                reqwest::Method::DELETE,
                &format!("/{id}?revision={}", paused["revision"]),
                None
            )
            .await
            .status(),
        200
    );
}
/// O último agente usado nas sessões não decide o da tarefa: sem agente no pedido, ela nasce no Claude.
#[cfg(unix)]
#[tokio::test]
async fn scheduled_routes_store_claude_instead_of_the_last_used_agent() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::start().await;
    let home = fixture._home.path();
    std::fs::create_dir_all(home.join("bin")).unwrap();
    for name in ["claude", "opencode"] {
        let program = home.join("bin").join(name);
        std::fs::write(&program, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/runtime-config.json"), r#"{"last_session_provider":"opencode"}"#).unwrap();
    let mut asked = fixture.agentless();
    asked["request_id"] = json!("req-1");
    asked["target"]["launch"]["engine"] = json!("");
    let response = fixture.request(reqwest::Method::POST, "", Some(asked.clone())).await;
    assert_eq!(response.status(), 201);
    let task: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(task["target"]["launch"]["provider"], "claude", "{task}");
    // O agente gravado pelo servidor não faz a repetição do mesmo pedido parecer outro.
    let response = fixture.request(reqwest::Method::POST, "", Some(asked)).await;
    assert_eq!(response.status(), 201);
    let again: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(again["id"], task["id"]);
}
/// Sem nenhum agente instalado não há padrão a gravar.
#[tokio::test]
async fn scheduled_routes_ask_for_the_agent_when_there_is_no_default() {
    let fixture = Fixture::start().await;
    let response = fixture.request(reqwest::Method::POST, "", Some(fixture.agentless())).await;
    let status = response.status().as_u16();
    let refused: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!((status, refused["detail"]["code"].as_str()), (409, Some("scheduled_agent_required")), "{refused}");
}
/// Pedido de sessão para agente cobrado por chave só grava com o sim do dono; a escolha feita no app já é dele.
#[tokio::test]
async fn scheduled_routes_ask_the_owner_before_a_session_schedules_a_paid_agent() {
    let fixture = Fixture::start().await;
    let mut input = fixture.input();
    input["target"]["launch"]["provider"] = json!("opencode");
    let send = async |body: Value| {
        let response = fixture.request(reqwest::Method::POST, "", Some(body)).await;
        let status = response.status().as_u16();
        (status, serde_json::from_slice::<Value>(&response.bytes().await.unwrap()).unwrap())
    };
    let mut asked = input.clone();
    asked["creator"] = json!("sessao");
    let (status, refused) = send(asked.clone()).await;
    assert_eq!((status, refused["detail"]["code"].as_str()), (409, Some("scheduled_paid_agent_unconfirmed")), "{refused}");
    asked["confirm_paid"] = json!(true);
    let (status, confirmed) = send(asked).await;
    assert_eq!((status, &confirmed["target"]["launch"]["provider"]), (201, &json!("opencode")), "{confirmed}");
    assert!(confirmed.get("creator").is_none() && confirmed.get("confirm_paid").is_none(), "{confirmed}");
    assert_eq!(send(input).await.0, 201, "pelo app, a escolha é da pessoa");
    // Sem a CLI para responder, o token gravado diz que a conta é de assinatura.
    let account = fixture._home.path().join(".claude");
    std::fs::create_dir_all(&account).unwrap();
    std::fs::write(account.join(".credentials.json"), r#"{"claudeAiOauth":{"accessToken":"fixture"}}"#).unwrap();
    let (status, _) = send({
        let mut task = fixture.input();
        task["target"]["launch"]["provider"] = json!("claude");
        task["creator"] = json!("sessao");
        task
    }).await;
    assert_eq!(status, 201, "agente de assinatura não pede confirmação");
    let (status, refused) = send({
        let mut task = fixture.agentless();
        task["target"]["launch"]["model"] = json!("opus");
        task["creator"] = json!("sessao");
        task
    }).await;
    assert_eq!((status, refused["detail"]["code"].as_str()), (400, Some("scheduled_model_without_agent")), "{refused}");
}
/// Religar ou mudar o horário de uma tarefa paga já gravada também gasta; pausar e mudar o texto, não.
#[tokio::test]
async fn scheduled_routes_ask_the_owner_before_a_session_makes_a_paid_task_run_more() {
    let fixture = Fixture::start().await;
    let mut input = fixture.input();
    input["target"]["launch"]["provider"] = json!("opencode");
    let send = async |method: reqwest::Method, path: String, body: Value| {
        let response = fixture.request(method, &path, Some(body)).await;
        let status = response.status().as_u16();
        (status, serde_json::from_slice::<Value>(&response.bytes().await.unwrap()).unwrap())
    };
    let (_, task) = send(reqwest::Method::POST, String::new(), input).await;
    let path = format!("/{}", task["id"].as_str().unwrap());
    let mut revision = task["revision"].clone();
    let schedule = json!({"kind": "interval", "minutes": 5});
    for (method, path, body) in [
        (reqwest::Method::PUT, path.clone(), json!({"schedule": schedule})),
        (reqwest::Method::PUT, path.clone(), json!({"enabled": true})),
        (reqwest::Method::PATCH, format!("{path}/enabled"), json!({"enabled": true})),
    ] {
        let mut asked = body.clone();
        asked["revision"] = revision.clone();
        asked["creator"] = json!("sessao");
        let (status, refused) = send(method.clone(), path.clone(), asked.clone()).await;
        assert_eq!((status, refused["detail"]["code"].as_str()), (409, Some("scheduled_paid_agent_unconfirmed")), "{body}: {refused}");
        asked["confirm_paid"] = json!(true);
        let (status, saved) = send(method, path, asked).await;
        assert_eq!(status, 200, "{body}: {saved}");
        revision = saved["revision"].clone();
    }
    let (status, saved) = send(reqwest::Method::PUT, path.clone(), json!({"prompt": "Outro pedido.", "revision": revision, "creator": "sessao"})).await;
    assert_eq!(status, 200, "{saved}");
    let (status, saved) = send(reqwest::Method::PATCH, format!("{path}/enabled"), json!({"enabled": false, "revision": saved["revision"], "creator": "sessao"})).await;
    assert_eq!(status, 200, "{saved}");
}
#[tokio::test]
async fn scheduled_routes_refuse_guests_internal_templates_and_missing_lives() {
    let fixture = Fixture::start().await;
    assert!(matches!(
        reqwest::Client::new()
            .get(&fixture.base)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401 | 403
    ));
    let mut invalid = fixture.input();
    invalid["target"]["launch"]["creator"] = json!("other");
    assert_eq!(
        fixture
            .request(reqwest::Method::POST, "", Some(invalid))
            .await
            .status(),
        400
    );
    let mut missing = fixture.input();
    missing["target"] = json!({"kind":"session","name":"missing"});
    assert_eq!(
        fixture
            .request(reqwest::Method::POST, "", Some(missing))
            .await
            .status(),
        404
    );
    assert_eq!(
        fixture
            .request(reqwest::Method::POST, "", Some(json!({"name":"t"})))
            .await
            .status(),
        400
    );
}

#[tokio::test]
async fn scheduled_routes_bound_writer_refuses_another_life_before_queueing() {
    let directory = tempfile::tempdir().unwrap();
    let registry = crate::session_write_input::registry().await;
    crate::session_write_input::open_headless(&registry, directory.path(), "same-name", "written")
        .await;
    let state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    assert!(state.state.runtime.set(registry).is_ok());
    let (status, body) = hangar_server::session_write::input::write_bound_input(
        &state,
        "same-name",
        "previous-life",
        None,
        "Revise.",
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(body["detail"]["code"], "scheduled_session_changed");
    let (status, _) = hangar_server::session_write::input::write_bound_input(
        &state,
        "same-name",
        "k-same-name",
        None,
        "Revise.",
    )
    .await;
    assert_eq!(status, 200);
    // A tarefa não para na vida antiga: segue a que atende o nome agora e manda nela.
    let state = Arc::new(state);
    let (name, key) = hangar_server::scheduled_tasks::follow(&state, false, "same-name", "previous-life", None)
        .await
        .unwrap_or_else(|outcome| panic!("{:?}", outcome.error));
    assert_eq!((name.as_str(), key.as_str()), ("same-name", "k-same-name"));
}

/// Sem sessão com o nome nem conversa gravada para retomar, a execução falha sem enviar; o convidado não retoma.
#[tokio::test]
async fn scheduled_follow_without_a_session_or_conversation_fails_before_writing() {
    let directory = tempfile::tempdir().unwrap();
    let registry = crate::session_write_input::registry().await;
    let mut state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    state.accounts = AccountService::new(AccountEnvironment::from_map(
        [("HOME".into(), directory.path().to_string_lossy().into_owned())].into(),
    ));
    assert!(state.state.runtime.set(registry).is_ok());
    let state = Arc::new(state);
    for guest in [false, true] {
        let outcome = hangar_server::scheduled_tasks::follow(&state, guest, "gone", "k-gone", None)
            .await
            .unwrap_err();
        assert_eq!(outcome.status, hangar_scheduled_tasks::Status::Failed, "guest={guest}");
        assert!(outcome.error.is_some_and(|error| error.contains("não existe")), "guest={guest}");
    }
}

/// A edição vincula a vida que atende o nome agora, com a conversa atual, em vez de pedir o destino de novo.
#[tokio::test]
async fn scheduled_routes_bind_the_current_life_instead_of_refusing_a_changed_one() {
    let directory = tempfile::tempdir().unwrap();
    let registry = crate::session_write_input::registry().await;
    crate::session_write_input::open_headless(&registry, directory.path(), "same-name", "written").await;
    let fixture = Fixture::with_runtime(registry, "after-clear").await;
    let mut input = fixture.input();
    input["target"] = json!({"kind":"session","name":"same-name","session_key":"previous-life","conversation":"before-clear"});
    let response = fixture.request(reqwest::Method::POST, "", Some(input)).await;
    assert_eq!(response.status(), 201);
    let task: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(task["target"], json!({"kind":"session","name":"same-name","session_key":"k-same-name","conversation":"after-clear"}));
}

/// A sessão de destino renomeada some da lista pelo nome antigo, mas a execução a segue pela chave: o agente vem do registro.
#[tokio::test]
async fn scheduled_routes_ask_the_owner_when_the_paid_session_was_renamed() {
    let fixture = Fixture::without_sessions().await;
    let home = fixture._home.path();
    let response = fixture.request(reqwest::Method::POST, "", Some(fixture.input())).await;
    assert_eq!(response.status(), 201);
    let task: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let id = task["id"].as_str().unwrap();
    let key = "0123456789abcdef0123456789abcdef";
    rusqlite::Connection::open(home.join(".hangar/scheduled-tasks.sqlite3")).unwrap()
        .execute("UPDATE scheduled_tasks SET body = json_set(body, '$.target', json(?2)) WHERE id = ?1",
            [id, json!({"kind":"session","name":"old-name","session_key":key}).to_string().as_str()]).unwrap();
    let spec: hangar_server::session_open::SessionSpec = serde_json::from_value(json!({"version":1,"key":key,"name":"new-name",
        "cwd":home,"provider":"opencode","surface":"terminal","account":{"kind":"default"},"account_source":"default","jev":false,
        "read_only":false,"created_at":100.0})).unwrap();
    hangar_server::session_open::record::write(home, &spec).unwrap();
    let body = json!({"enabled":true,"revision":task["revision"],"creator":"sessao"});
    let response = fixture.request(reqwest::Method::PATCH, &format!("/{id}/enabled"), Some(body)).await;
    let status = response.status().as_u16();
    let refused: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!((status, refused["detail"]["code"].as_str()), (409, Some("scheduled_paid_agent_unconfirmed")), "{refused}");
}

/// A descoberta diz qual conversa a sessão mostra agora (a do `/clear`, na mesma chave).
struct CurrentConversation(&'static str);
impl hangar_server::locate::Locate for CurrentConversation {
    fn info<'a>(
        &'a self,
        _name: &'a str,
    ) -> hangar_server::locate::BoxFuture<
        'a,
        Result<Option<hangar_server::transcript::InternalInfo>, hangar_server::locate::InfoFailed>,
    > {
        Box::pin(async move {
            Ok(Some(
                serde_json::from_value(json!({"provider":"claude-headless","session_key":self.0}))
                    .unwrap(),
            ))
        })
    }
}

#[tokio::test]
async fn scheduled_routes_bound_writer_refuses_the_conversation_after_clear_in_the_same_life() {
    let directory = tempfile::tempdir().unwrap();
    let registry = crate::session_write_input::registry().await;
    crate::session_write_input::open_headless(&registry, directory.path(), "same-name", "written")
        .await;
    let mut state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    state.side.locate = Arc::new(CurrentConversation("after-clear"));
    assert!(state.state.runtime.set(registry).is_ok());
    let (status, body) = hangar_server::session_write::input::write_bound_input(
        &state,
        "same-name",
        "k-same-name",
        Some("before-clear"),
        "Revise.",
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(body["detail"]["code"], "scheduled_session_changed");
    let (status, _) = hangar_server::session_write::input::write_bound_input(
        &state,
        "same-name",
        "k-same-name",
        Some("after-clear"),
        "Revise.",
    )
    .await;
    assert_eq!(status, 200);
    // A tarefa manda sem conferir a conversa gravada: a nova, depois do `/clear`, recebe o pedido.
    let state = Arc::new(state);
    let (name, key) = hangar_server::scheduled_tasks::follow(&state, false, "same-name", "k-same-name", Some("before-clear"))
        .await
        .unwrap_or_else(|outcome| panic!("{:?}", outcome.error));
    let (status, _) = hangar_server::session_write::input::write_bound_input(&state, &name, &key, None, "Revise.").await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn scheduled_routes_create_with_the_same_request_id_returns_the_first_task() {
    let fixture = Fixture::start().await;
    let mut body = fixture.input();
    body["request_id"] = json!("desktop-req_01");
    let first = fixture
        .request(reqwest::Method::POST, "", Some(body.clone()))
        .await;
    assert_eq!(first.status(), 201);
    let first: Value = serde_json::from_slice(&first.bytes().await.unwrap()).unwrap();
    // Quem pediu já fechou: a repetição devolve a tarefa sem procurar de quem herdar o agente.
    body["creator"] = json!("sessao-fechada");
    let again = fixture.request(reqwest::Method::POST, "", Some(body)).await;
    assert_eq!(again.status(), 201);
    let again: Value = serde_json::from_slice(&again.bytes().await.unwrap()).unwrap();
    assert_eq!(again["id"], first["id"]);
    let list = fixture.request(reqwest::Method::GET, "", None).await;
    let list: Value = serde_json::from_slice(&list.bytes().await.unwrap()).unwrap();
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
    let mut invalid = fixture.input();
    invalid["request_id"] = json!("não vale");
    assert_eq!(
        fixture
            .request(reqwest::Method::POST, "", Some(invalid))
            .await
            .status(),
        400
    );
}

#[tokio::test]
async fn scheduled_routes_verified_guest_never_lists_even_with_forwarded_owner_bearer() {
    use axum::extract::{ConnectInfo, State};
    use hangar_server::share::caller::{Caller, GuestGrant};
    let state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    let mut request = axum::extract::Request::builder()
        .uri("/api/scheduled-tasks")
        .header("authorization", "Bearer fixture-owner")
        .body(axum::body::Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(Caller::Guest(Arc::new(GuestGrant {
            token: "fixture-guest".into(),
            token_hash: "fixture-hash".into(),
            sessions: Default::default(),
            pair_roots: vec![],
            invite: true,
        })));
    let response = hangar_server::scheduled_tasks::collection(
        State(Arc::new(state)),
        ConnectInfo("127.0.0.1:1234".parse().unwrap()),
        request,
    )
    .await;
    assert_eq!(response.status(), 403);
}

#[tokio::test]
async fn scheduled_routes_connect_approved_owner_device_gets_reads_and_mutations() {
    let fixture = Fixture::surface(true).await;
    assert_eq!(
        reqwest::Client::new()
            .get(&fixture.base)
            .bearer_auth("fixture-owner")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        fixture
            .request(reqwest::Method::GET, "", None)
            .await
            .status(),
        200
    );
    let created = fixture
        .request(reqwest::Method::POST, "", Some(fixture.input()))
        .await;
    assert_eq!(created.status(), 201);
    let task: Value = serde_json::from_slice(&created.bytes().await.unwrap()).unwrap();
    let id = task["id"].as_str().unwrap();
    let mut update = fixture.input();
    update["name"] = json!("Editada");
    update["revision"] = task["revision"].clone();
    let updated = fixture
        .request(reqwest::Method::PUT, &format!("/{id}"), Some(update))
        .await;
    assert_eq!(updated.status(), 200);
    let task: Value = serde_json::from_slice(&updated.bytes().await.unwrap()).unwrap();
    let paused = fixture
        .request(
            reqwest::Method::PATCH,
            &format!("/{id}/enabled"),
            Some(json!({"enabled":false,"revision":task["revision"]})),
        )
        .await;
    assert_eq!(paused.status(), 200);
    let task: Value = serde_json::from_slice(&paused.bytes().await.unwrap()).unwrap();
    assert_eq!(
        fixture
            .request(
                reqwest::Method::DELETE,
                &format!("/{id}?revision={}", task["revision"]),
                None
            )
            .await
            .status(),
        200
    );
}

#[tokio::test]
async fn scheduled_regression_invalid_owner_credentials_are_counted_and_blocked() {
    let fixture = Fixture::start().await;
    let client = reqwest::Client::new();
    let first = client
        .get(&fixture.base)
        .bearer_auth("wrong-owner")
        .header("x-forwarded-for", "198.51.100.51")
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 401);
    let mut blocked = false;
    for _ in 0..12 {
        let status = client
            .get(&fixture.base)
            .bearer_auth("wrong-owner")
            .header("x-forwarded-for", "198.51.100.51")
            .send()
            .await
            .unwrap()
            .status();
        if status == 429 {
            blocked = true;
            break;
        }
        assert_eq!(status, 401);
    }
    assert!(blocked, "a rota deve usar a admissão que conta falhas");
}

#[tokio::test]
async fn scheduled_regression_bound_sleep_queue_cannot_bypass_a_closed_ingress() {
    use hangar_server::runtime::gateway::RuntimeRegistry;
    use std::time::Duration;
    let home = tempfile::tempdir().unwrap();
    let env = AccountEnvironment::for_home(home.path());
    let directory = home.path().join(".hangar/codex-sessions");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("sleeping.json"),json!({"name":"sleeping","key":"old-life","headless":true,"asleep":{"wake_surface":"headless","since":1.0}}).to_string()).unwrap();
    let registry = Arc::new(
        RuntimeRegistry::new("fixture-instance".into())
        .with_codex_environment(env),
    );
    registry.bind_lifecycle();
    registry
        .ingress()
        .close("sleeping", Duration::ZERO)
        .await
        .unwrap();
    registry.wake("sleeping", "old-life");
    let mut state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    state.write_gate_wait = Duration::ZERO;
    assert!(state.state.runtime.set(registry.clone()).is_ok());
    let (status, _) = hangar_server::session_write::input::write_bound_input(
        &state,
        "sleeping",
        "old-life",
        None,
        "Não escreva depois do fechamento.",
    )
    .await;
    assert_eq!(status, 409);
    assert!(
        !home
            .path()
            .join(".claude/.hangar-queue/runtime/old-life.json")
            .exists()
    );
    registry.ingress().open("sleeping");
}

#[tokio::test]
async fn scheduled_regression_due_task_waits_for_the_actual_restore_barrier() {
    use chrono::{DateTime, Utc};
    use hangar_scheduled_tasks::{
        Attempt, Clock, Engine, Error, Host, HostFuture, Outcome, Schedule, Status, Store, Target,
        TaskInput,
    };
    use std::future::Future;
    use std::sync::Mutex;
    use std::task::Poll;
    struct TestClock(Mutex<DateTime<Utc>>);
    impl Clock for TestClock {
        fn now(&self) -> DateTime<Utc> {
            *self.0.lock().unwrap()
        }
    }
    struct TestHost(tokio::sync::mpsc::UnboundedSender<String>);
    impl Host for TestHost {
        fn prepare_target<'a>(&'a self, target: Target, _guest: Option<&'a str>) -> HostFuture<'a, Result<Target, Error>> {
            Box::pin(async move { Ok(target) })
        }
        fn is_open(&self, _name: &str) -> HostFuture<'_, Result<bool, Error>> {
            Box::pin(async { Ok(false) })
        }
        fn dispatch(&self, attempt: Attempt) -> HostFuture<'_, Outcome> {
            Box::pin(async move {
                self.0.send(attempt.task.input.prompt).unwrap();
                Outcome {
                    status: Status::Sent,
                    error: None,
                    session: Some(attempt.session_name),
                    disable: false,
                }
            })
        }
    }
    let home = tempfile::tempdir().unwrap();
    let now = DateTime::parse_from_rfc3339("2026-11-12T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let clock = Arc::new(TestClock(Mutex::new(now)));
    let (started, mut received) = tokio::sync::mpsc::unbounded_channel();
    let engine = Arc::new(Engine::new(
        Arc::new(Store::open(&home.path().join("tasks.sqlite")).unwrap()),
        chrono_tz::UTC,
        Arc::new(TestHost(started)),
        clock.clone(),
    ));
    let task = engine
        .create(TaskInput {
            name: "Revisão".into(),
            prompt: "Depois do restauro.".into(),
            enabled: true,
            schedule: Schedule::Interval { minutes: 5 },
            target: Target::New {
                launch: json!({"cwd":home.path()}),
                worktree: false,
                base: None,
            },
            visibility: hangar_scheduled_tasks::Visibility::Visible,
        })
        .await
        .unwrap();
    *clock.0.lock().unwrap() = now + chrono::Duration::hours(2);
    let mut state = crate::common::test_state("127.0.0.1:0".parse().unwrap(), "fixture-internal", "fixture-owner");
    state.accounts = AccountService::new(AccountEnvironment::from_map(
        [
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "USERPROFILE".into(),
                home.path().to_string_lossy().into_owned(),
            ),
            ("CP_AUTOMACOES".into(), "1".into()),
        ]
        .into(),
    ));
    state.startup = hangar_server::startup::Readiness::pending();
    let startup = state.startup.clone();
    state.scheduled_tasks = Arc::new(hangar_server::scheduled_tasks::Service::from_engine(
        engine.clone(),
    ));
    let restored = hangar_server::startup::Readiness::pending();
    let mut producer = Box::pin(hangar_server::scheduled_tasks::run_after_restoration(
        Arc::new(state),
        restored.clone(),
    ));
    assert!(
        std::future::poll_fn(|cx| Poll::Ready(producer.as_mut().poll(cx)))
            .await
            .is_pending()
    );
    startup.finish();
    assert!(
        std::future::poll_fn(|cx| Poll::Ready(producer.as_mut().poll(cx)))
            .await
            .is_pending()
    );
    assert_eq!(engine.list().await.unwrap()[0].last_status, Status::Never);
    assert!(received.try_recv().is_err());
    restored.finish();
    let worker = tokio::spawn(producer);
    assert_eq!(received.recv().await.unwrap(), "Depois do restauro.");
    let reserved = engine
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id == task.id)
        .unwrap();
    assert_eq!(
        reserved.next_run_at.as_deref(),
        Some("2026-11-12T14:05:00+00:00")
    );
    worker.abort();
    let _ = worker.await;
}

/// Servidor com dois convidados de login (Ana e Bia, a mesma pasta) e o despachante ligado.
struct GuestServer {
    home: tempfile::TempDir,
    root: std::path::PathBuf,
    base: String,
    state: Arc<AppState>,
    tasks: [tokio::task::JoinHandle<()>; 2],
}
impl Drop for GuestServer {
    fn drop(&mut self) {
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}
impl GuestServer {
    async fn start() -> Self {
        use hangar_server::login_guests::{Service, Settings};
        let home = crate::physical_tempdir();
        let root = home.path().join("guest-root");
        std::fs::create_dir_all(root.join("proj")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut state = crate::common::test_state(address, "fixture-internal", "fixture-owner");
        state.accounts = AccountService::new(AccountEnvironment::for_home(home.path()));
        let service = Service::new(Settings {
            guests: home.path().join(".claude/guests.json"),
            vault: home.path().join("vault.json"),
            runtime_config: home.path().join("runtime-config.json"),
            sync_enabled: false,
            bootstrap: String::new(),
            secret: b"fixture".to_vec(),
            secure: false,
            rate_max: 10.into(),
            rate_window: 300.into(),
        });
        for (name, id) in [("Ana", "ana"), ("Bia", "bia")] {
            service.store.create(name, root.to_str().unwrap(), false, true, id.into(), format!("{id}-token")).unwrap();
        }
        state.share = None;
        state.login_guests = Arc::new(service);
        let state = Arc::new(state);
        let dispatcher = tokio::spawn(hangar_server::scheduled_tasks::run_after_restoration(
            state.clone(),
            hangar_server::startup::Readiness::default(),
        ));
        let router = hangar_server::routes::router(state.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await
                .unwrap();
        });
        Self { home, root, base: format!("http://{address}/api/scheduled-tasks"), state, tasks: [dispatcher, server] }
    }
    async fn call(&self, token: &str, method: reqwest::Method, suffix: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, format!("{}{suffix}", self.base)).bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }
    fn input(&self, cwd: &std::path::Path) -> Value {
        json!({"name":"Revisão","prompt":"Revise as mudanças.","enabled":true,"schedule":{"kind":"interval","minutes":10},
            "target":{"kind":"new","launch":{"cwd":cwd,"provider":"claude"},"worktree":false}})
    }
    /// O resultado da execução pedida, como a lista mostra a quem a pediu.
    async fn settled(&self, token: &str, id: &str) -> Value {
        self.settled_after(token, id, &Value::Null).await
    }
    /// O resultado de uma execução depois de `previous` (a leitura da execução anterior).
    async fn settled_after(&self, token: &str, id: &str, previous: &Value) -> Value {
        let settled = async {
            loop {
                let (_, list) = self.call(token, reqwest::Method::GET, "", None).await;
                let task = list["tasks"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
                if !matches!(task["last_status"].as_str(), Some("never" | "dispatching")) && task["last_run_at"] != previous["last_run_at"] {
                    return task;
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(60), settled).await.expect("a execução da tarefa não terminou")
    }
}

#[tokio::test]
async fn scheduled_routes_login_guest_reaches_only_its_own_tasks() {
    use reqwest::Method;
    let server = GuestServer::start().await;
    let owner = "fixture-owner";
    let mut owned = server.input(server.home.path());
    owned["request_id"] = json!("owner-req");
    let (status, owner_task) = server.call(owner, Method::POST, "", Some(owned)).await;
    assert_eq!(status, 201, "{owner_task}");
    let (id, revision) = (owner_task["id"].as_str().unwrap(), owner_task["revision"].as_u64().unwrap());

    let (status, list) = server.call("ana-token", Method::GET, "", None).await;
    assert_eq!((status, &list["tasks"]), (200, &json!([])), "a tarefa do dono não aparece ao convidado: {list}");
    for (method, suffix, body) in [
        (Method::PUT, format!("/{id}"), Some(json!({"prompt":"Outro.","revision":revision}))),
        (Method::PATCH, format!("/{id}/enabled"), Some(json!({"enabled":false,"revision":revision}))),
        (Method::DELETE, format!("/{id}?revision={revision}"), None),
        (Method::POST, format!("/{id}/run"), None),
    ] {
        let (status, body) = server.call("ana-token", method.clone(), &suffix, body).await;
        assert_eq!((status, body["detail"]["code"].as_str()), (404, Some("scheduled_task_not_found")), "{method} {suffix}: {body}");
    }

    let (status, refused) = server.call("ana-token", Method::POST, "", Some(server.input(server.home.path()))).await;
    assert_eq!(status, 403, "conversa nova fora da pasta do convidado: {refused}");
    let mut reused = server.input(&server.root.join("proj"));
    reused["request_id"] = json!("owner-req");
    let (status, repeated) = server.call("ana-token", Method::POST, "", Some(reused)).await;
    assert_eq!(status, 409, "o request_id do dono não devolve a tarefa dele: {repeated}");

    let (status, ana_task) = server.call("ana-token", Method::POST, "", Some(server.input(&server.root.join("proj")))).await;
    assert_eq!(status, 201, "{ana_task}");
    let ana_id = ana_task["id"].as_str().unwrap();
    let (_, list) = server.call("ana-token", Method::GET, "", None).await;
    assert_eq!(list["tasks"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect::<Vec<_>>(), vec![json!(ana_id)]);
    let (_, list) = server.call("bia-token", Method::GET, "", None).await;
    assert_eq!(list["tasks"], json!([]), "a de outro convidado também não aparece");
    let (status, _) = server.call("bia-token", Method::PATCH, &format!("/{ana_id}/enabled"), Some(json!({"enabled":false,"revision":1}))).await;
    assert_eq!(status, 404);

    let (status, list) = server.call(owner, Method::GET, "", None).await;
    assert_eq!(status, 200);
    let tasks = list["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["id"], owner_task["id"]);
    assert!(tasks[0].get("guest").is_none(), "a do dono segue como antes: {}", tasks[0]);
    assert_eq!(tasks[1]["guest"], "ana", "o dono vê de quem é a tarefa");

    let (status, edited) = server.call("ana-token", Method::PUT, &format!("/{ana_id}"), Some(json!({"prompt":"De novo.","revision":1}))).await;
    assert_eq!((status, edited["prompt"].as_str()), (200, Some("De novo.")), "{edited}");
    let (status, _) = server.call("ana-token", Method::DELETE, &format!("/{ana_id}?revision={}", edited["revision"]), None).await;
    assert_eq!(status, 200);
    let (_, list) = server.call(owner, Method::GET, "", None).await;
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
}

/// A tarefa que esta versão não lê aparece à parte para quem é dono dela, e só o apagar funciona.
#[tokio::test]
async fn scheduled_routes_list_the_unreadable_task_apart_and_delete_it_without_revision() {
    use reqwest::Method;
    let server = GuestServer::start().await;
    let owner = "fixture-owner";
    let (status, owner_task) = server.call(owner, Method::POST, "", Some(server.input(server.home.path()))).await;
    assert_eq!(status, 201, "{owner_task}");
    let (status, ana_task) = server.call("ana-token", Method::POST, "", Some(server.input(&server.root.join("proj")))).await;
    assert_eq!(status, 201, "{ana_task}");
    let (owner_id, ana_id) = (owner_task["id"].as_str().unwrap(), ana_task["id"].as_str().unwrap());
    let database = rusqlite::Connection::open(server.home.path().join(".hangar/scheduled-tasks.sqlite3")).unwrap();
    database
        .execute("UPDATE scheduled_tasks SET body = json_set(body, '$.schedule.kind', 'monthly') WHERE id = ?1", [ana_id])
        .unwrap();

    let (status, list) = server.call(owner, Method::GET, "", None).await;
    assert_eq!(status, 200, "{list}");
    let ids = |list: &Value, field: &str| list[field].as_array().unwrap().iter().map(|row| row["id"].clone()).collect::<Vec<_>>();
    assert_eq!((ids(&list, "tasks"), ids(&list, "unreadable")), (vec![json!(owner_id)], vec![json!(ana_id)]));
    assert_eq!(list["unreadable"][0]["name"], "Revisão");
    assert!(list["unreadable"][0]["reason"].as_str().unwrap().contains("monthly"), "{list}");
    let (_, list) = server.call("ana-token", Method::GET, "", None).await;
    assert_eq!((ids(&list, "tasks"), ids(&list, "unreadable")), (vec![], vec![json!(ana_id)]));
    let (_, list) = server.call("bia-token", Method::GET, "", None).await;
    assert_eq!((ids(&list, "tasks"), ids(&list, "unreadable")), (vec![], vec![]), "a de outro convidado não aparece");

    let (status, body) = server.call("bia-token", Method::DELETE, &format!("/{ana_id}"), None).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (404, Some("scheduled_task_not_found")));
    let (status, body) = server.call(owner, Method::DELETE, &format!("/{owner_id}"), None).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (400, Some("scheduled_task_invalid")), "a legível segue exigindo a revisão");
    let (status, body) = server.call("ana-token", Method::DELETE, &format!("/{ana_id}"), None).await;
    assert_eq!(status, 200, "{body}");
    let (_, list) = server.call(owner, Method::GET, "", None).await;
    assert_eq!((ids(&list, "tasks"), ids(&list, "unreadable")), (vec![json!(owner_id)], vec![]));
}

#[cfg(unix)]
#[tokio::test]
async fn scheduled_guest_conversation_opens_as_the_guest_and_not_after_removal() {
    use reqwest::Method;
    // A abertura lê o ambiente do processo.
    if crate::run_in_clean_process("scheduled_tasks::scheduled_guest_conversation_opens_as_the_guest_and_not_after_removal") {
        return;
    }
    let server = GuestServer::start().await;
    let (status, task) = server.call("ana-token", Method::POST, "", Some(server.input(&server.root.join("proj")))).await;
    assert_eq!(status, 201, "{task}");
    let id = task["id"].as_str().unwrap();

    // O dono muda a pasta da Ana: a conversa nova abre pelas regras dela de agora, não pelas do dono.
    let moved = server.home.path().join("outra");
    std::fs::create_dir_all(&moved).unwrap();
    server.state.login_guests.store.update("ana", moved.to_str().unwrap(), false, true).unwrap();
    assert_eq!(server.call("ana-token", Method::POST, &format!("/{id}/run"), None).await.0, 202);
    let ran = server.settled("ana-token", id).await;
    assert_eq!(ran["last_status"], "failed", "{ran}");
    assert!(ran["last_error"].as_str().unwrap().contains("dentro da pasta dele"), "{ran}");

    // Cadastro ilegível não é convidado removido: falha que tenta de novo, e a tarefa segue ligada.
    let guests = server.home.path().join(".claude/guests.json");
    let saved = std::fs::read(&guests).unwrap();
    std::fs::write(&guests, "ilegível").unwrap();
    assert_eq!(server.call("fixture-owner", Method::POST, &format!("/{id}/run"), None).await.0, 202);
    let ran = server.settled_after("fixture-owner", id, &ran).await;
    assert_eq!((ran["last_status"].as_str(), ran["enabled"].as_bool()), (Some("failed"), Some(true)), "{ran}");
    assert!(ran["last_error"].as_str().unwrap().contains("ilegível"), "{ran}");
    std::fs::write(&guests, saved).unwrap();

    server.state.login_guests.store.delete("ana").unwrap();
    assert_eq!(server.call("fixture-owner", Method::POST, &format!("/{id}/run"), None).await.0, 202);
    let ran = server.settled_after("fixture-owner", id, &ran).await;
    assert_eq!(ran["last_status"], "failed", "{ran}");
    assert!(ran["last_error"].as_str().unwrap().contains("removido"), "{ran}");
    assert_eq!((ran["enabled"].as_bool(), &ran["next_run_at"]), (Some(false), &Value::Null), "convidado removido desliga a tarefa: {ran}");
    // O dono ainda edita a tarefa que ficou, sem trocar o destino.
    let (status, edited) = server.call("fixture-owner", Method::PUT, &format!("/{id}"), Some(json!({"name":"Da Ana","revision":ran["revision"]}))).await;
    assert_eq!((status, edited["name"].as_str()), (200, Some("Da Ana")), "{edited}");
}

/// Sem o Connect nada é gravado, e o convidado não abre endereço que recebe da internet.
#[tokio::test]
async fn scheduled_routes_a_webhook_task_is_the_owners_and_needs_connect() {
    use reqwest::Method;
    let server = GuestServer::start().await;
    let by_webhook = |cwd: &std::path::Path| {
        let mut input = server.input(cwd);
        input["schedule"] = json!({"kind": "webhook", "source": "other", "signature": null});
        input
    };
    let (status, body) = server.call("ana-token", Method::POST, "", Some(by_webhook(&server.root))).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (403, Some("scheduled_webhook_owner_only")), "{body}");
    let (status, body) = server.call("fixture-owner", Method::POST, "", Some(by_webhook(server.home.path()))).await;
    assert_eq!((status, body["detail"]["code"].as_str()), (409, Some("connect_unlinked")), "{body}");
    let (_, list) = server.call("fixture-owner", Method::GET, "?webhooks=1", None).await;
    assert_eq!(list["tasks"], json!([]));
    assert_eq!(list["webhook"], json!({"available": false, "reason": "connect_unlinked"}));
    let (_, list) = server.call("ana-token", Method::GET, "?webhooks=1", None).await;
    assert!(list.get("webhook").is_none(), "{list}");
}

/// O app anterior quebra com o gatilho novo: ele recebe a tarefa como ilegível e só pode apagá-la.
#[tokio::test]
async fn scheduled_routes_hide_the_webhook_task_from_an_app_that_does_not_know_it() {
    use hangar_scheduled_tasks::{Endpoint, Store, TaskInput};
    use reqwest::Method;
    let server = GuestServer::start().await;
    let owner = "fixture-owner";
    let mut input = server.input(server.home.path());
    input["schedule"] = json!({"kind": "webhook", "source": "github", "signature": null});
    let input: TaskInput = serde_json::from_value(input).unwrap();
    let endpoint = Endpoint { token_hash: "a".repeat(64), secret: vec![1] };
    // A rota só cria com o Connect ligado; aqui importa o que cada app lê.
    server.call(owner, Method::GET, "", None).await;
    Store::open(&server.home.path().join(".hangar/scheduled-tasks.sqlite3")).unwrap()
        .create_task(input, None, None, Some(("t1", &endpoint)), chrono::DateTime::UNIX_EPOCH, &chrono::Utc).unwrap();

    let (_, list) = server.call(owner, Method::GET, "?webhooks=1", None).await;
    assert_eq!((&list["tasks"][0]["id"], &list["tasks"][0]["webhook"]["problem"]), (&json!("t1"), &Value::Null), "{list}");
    let (_, list) = server.call(owner, Method::GET, "", None).await;
    assert_eq!((&list["tasks"], &list["unreadable"][0]["id"]), (&json!([]), &json!("t1")), "{list}");
    let (status, body) = server.call(owner, Method::GET, "/t1/webhook/deliveries", None).await;
    assert_eq!((status, &body["deliveries"]), (200, &json!([])), "{body}");
    let (status, _) = server.call("ana-token", Method::GET, "/t1/webhook/deliveries", None).await;
    assert_eq!(status, 404);
    assert_eq!(server.call(owner, Method::DELETE, "/t1", None).await.0, 200);
    let (_, list) = server.call(owner, Method::GET, "?webhooks=1", None).await;
    assert_eq!((&list["tasks"], &list["unreadable"]), (&json!([]), &json!([])));
}
