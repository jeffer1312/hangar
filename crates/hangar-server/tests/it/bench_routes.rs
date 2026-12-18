//! `/api/bench`: só o dono; com uma rodada ativa, outra é recusada (409 com o id) e o mesmo `request_id` devolve a
//! mesma rodada. As sessões são as simuladas da demonstração: nenhum agente roda.
use hangar_server::{auth::TrustedHosts, config::Config, routes::AppState};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const OWNER: &str = "bench-owner";

struct Fixture {
    _dir: tempfile::TempDir,
    base: String,
    task: tokio::task::JoinHandle<()>,
    service: Arc<hangar_bench::Service>,
    body: Value,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let body = hangar_bench::demo::write_suite(&dir.path().join("demo")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut state = AppState::new(Config {
            listen: address,
            internal_secret: "bench-internal".into(),
            auth_token: OWNER.into(),
            log_path: None,
            trusted: TrustedHosts::parse("127.0.0.1"),
        });
        let service = hangar_bench::Service::demo(dir.path().join("bench"));
        state.bench = service.clone();
        let router = hangar_server::routes::router(Arc::new(state));
        let task = tokio::spawn(async move {
            axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
        });
        Self { _dir: dir, base: format!("http://{address}"), task, service, body }
    }

    async fn call(&self, method: reqwest::Method, path: &str, owner: bool, body: Option<&Value>) -> (u16, Value) {
        let mut request = reqwest::Client::new().request(method, format!("{}{path}", self.base));
        if owner {
            request = request.bearer_auth(OWNER);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
    }

    async fn stopped(&self, run_id: &str) {
        let mut feed = self.service.subscribe();
        let done = |feed: &hangar_bench::Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == hangar_bench::Phase::Stopped);
        tokio::time::timeout(Duration::from_secs(60), feed.wait_for(done)).await.expect("a rodada parou").unwrap();
    }
}

fn code(body: &Value) -> &Value {
    &body["detail"]["code"]
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_reaches_the_bench() {
    let f = Fixture::start().await;
    use reqwest::Method;
    // Sem o token do dono a autenticação geral recusa antes (401); um convidado autenticado cai no 403 da rota.
    let (status, body) = f.call(Method::GET, "/api/bench/overview", false, None).await;
    assert!(matches!(status, 401 | 403), "{status} {body}");
    let (status, body) = f.call(Method::POST, "/api/bench/runs", false, Some(&f.body)).await;
    assert!(matches!(status, 401 | 403), "{status} {body}");
    let (status, body) = f.call(Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((status, &body["active"], &body["runs"]), (200, &Value::Null, &json!([])), "o convidado não começou nada");
    assert_eq!(f.call(Method::PUT, "/api/bench/overview", true, None).await.0, 405);
    assert_eq!(f.call(Method::GET, "/api/bench/nada", true, None).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_run_at_a_time_and_the_same_request_is_the_same_run() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let (status, started) = f.call(Method::POST, "/api/bench/runs", true, Some(&f.body)).await;
    assert_eq!(status, 202, "{started}");
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    assert_eq!(f.call(Method::POST, "/api/bench/runs", true, Some(&f.body)).await, (202, json!({"run_id": run_id})));
    let mut other = f.body.clone();
    other["request_id"] = json!("outro-clique");
    let (status, refused) = f.call(Method::POST, "/api/bench/runs", true, Some(&other)).await;
    assert_eq!((status, code(&refused), &refused["detail"]["params"]["run_id"]), (409, &json!("bench_run_active"), &json!(run_id)));

    let (status, overview) = f.call(Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((status, &overview["active"]["run_id"], &overview["active"]["total"]), (200, &json!(run_id), &json!(12)));
    let (status, run) = f.call(Method::GET, &format!("/api/bench/runs/{run_id}"), true, None).await;
    assert_eq!((status, &run["summary"]["run_id"], &run["cases"][0]["title"]), (200, &json!(run_id), &json!("Somar o frete no total do pedido")));
    assert!(run["verdict"]["all"]["kind"].is_string() && run["execs"].as_array().unwrap().len() == 12);
    assert_eq!(f.call(Method::GET, &format!("/api/bench/runs/{run_id}/execs/DEMO-1__demo-a"), true, None).await.0, 200);
    assert_eq!(code(&f.call(Method::GET, &format!("/api/bench/runs/{run_id}/execs/DEMO-9__x"), true, None).await.1), &json!("bench_run_not_found"));
    assert_eq!(f.call(Method::GET, "/api/bench/runs/nao-existe", true, None).await.0, 404);

    assert_eq!(f.call(Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await.0, 202);
    f.stopped(&run_id).await;
    let (status, again) = f.call(Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await;
    assert_eq!((status, code(&again)), (409, &json!("bench_run_not_active")));
    assert_eq!(f.call(Method::POST, "/api/bench/runs", true, Some(&f.body)).await, (202, json!({"run_id": run_id})), "o mesmo clique depois de parar");
    let (_, overview) = f.call(Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((&overview["active"], &overview["runs"][0]["state"]), (&Value::Null, &json!("stopped")));
}

/// R3 e R7 pelas rotas: o rascunho guarda as escolhas com versão (409 com o de agora), o `request_id` dele começa uma
/// rodada só e gira depois; competidores e estimativa respondem sobre a suíte da demonstração.
#[tokio::test(flavor = "multi_thread")]
async fn the_draft_holds_the_choices_and_its_request_id_starts_one_run() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let (status, draft) = f.call(Method::GET, "/api/bench/draft", true, None).await;
    assert_eq!(status, 200, "{draft}");
    let request_id = draft["request_id"].as_str().unwrap().to_owned();
    let choice = json!({"suite": f.body["suite"], "competitors": f.body["competitors"], "env": "clean", "repeat": 1});
    let (status, saved) = f.call(Method::PUT, "/api/bench/draft", true, Some(&json!({"expected_revision": draft["revision"], "new_run": choice}))).await;
    assert_eq!((status, &saved["new_run"], &saved["request_id"]), (200, &choice, &json!(request_id)));
    let (status, conflict) = f.call(Method::PUT, "/api/bench/draft", true, Some(&json!({"expected_revision": draft["revision"], "new_run": {}}))).await;
    assert_eq!((status, code(&conflict), &conflict["detail"]["params"]["draft"]), (409, &json!("bench_draft_conflict"), &saved));
    assert_eq!(f.call(Method::PUT, "/api/bench/draft", false, Some(&json!({"expected_revision": 1}))).await.0 / 100, 4, "só o dono");

    let file = f.body["competitors_file"].as_str().unwrap();
    let suite = f.body["suite"].as_str().unwrap();
    let path = format!("/api/bench/competitors?suite={}&file={}", percent(suite), percent(file));
    let (status, listed) = f.call(Method::GET, &path, true, None).await;
    assert_eq!((status, &listed["competitors"][0]["id"], &listed["competitors"][0]["ran_suite"]), (200, &json!("demo-a"), &json!(false)), "{listed}");
    let mut estimate = f.body.clone();
    for key in ["request_id", "competitors_file"] {
        estimate.as_object_mut().unwrap().remove(key);
    }
    estimate["competitors_file"] = json!(file);
    let (status, forecast) = f.call(Method::POST, "/api/bench/estimate", true, Some(&estimate)).await;
    assert_eq!((status, &forecast["unestimated"], &forecast["time_s"]), (200, &json!(6 * 2), &Value::Null), "{forecast}");
    assert!(forecast["max_usd"].as_f64().is_some());

    let mut start = f.body.clone();
    start["request_id"] = json!(request_id);
    let (status, first) = f.call(Method::POST, "/api/bench/runs", true, Some(&start)).await;
    assert_eq!(status, 202, "{first}");
    assert_eq!(f.call(Method::POST, "/api/bench/runs", true, Some(&start)).await, (202, first.clone()), "o segundo clique");
    let (_, next) = f.call(Method::GET, "/api/bench/draft", true, None).await;
    assert_ne!(next["request_id"], json!(request_id));
    assert_eq!(next["new_run"], choice);
    let run_id = first["run_id"].as_str().unwrap();
    assert_eq!(f.call(Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await.0, 202);
    f.stopped(run_id).await;
}

fn percent(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}
