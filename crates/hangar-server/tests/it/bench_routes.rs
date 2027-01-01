//! `/api/bench`: só o dono; com uma rodada ativa, outra é recusada (409 com o id) e o mesmo `request_id` devolve a
//! mesma rodada. As sessões são as simuladas da demonstração: nenhum agente roda.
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
        let mut state = crate::common::test_state(address, "bench-internal", OWNER);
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
        self.ended(run_id, hangar_bench::Phase::Stopped).await;
    }

    async fn ended(&self, run_id: &str, phase: hangar_bench::Phase) {
        let mut feed = self.service.subscribe();
        let ended = |feed: &hangar_bench::Feed| feed.finished.as_ref().is_some_and(|end| end.run_id == run_id && end.state == phase);
        tokio::time::timeout(Duration::from_secs(60), feed.wait_for(ended)).await.expect("a rodada terminou").unwrap();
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

/// A senha é a mesma do dono e do agente: sessão da bancada só abre com a chave que a própria bancada manda, e a rodada
/// pedida por quem se identifica como sessão é recusada.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_bench_opens_a_bench_session() {
    let f = Fixture::start().await;
    let send = |path: &str, headers: &[(&str, &str)], body: &Value| {
        let mut request = reqwest::Client::new().post(format!("{}{path}", f.base)).bearer_auth(OWNER).json(body);
        for (name, value) in headers { request = request.header(*name, *value); }
        async move {
            let response = request.send().await.unwrap();
            (response.status().as_u16(), serde_json::from_slice::<Value>(&response.bytes().await.unwrap()).unwrap_or(Value::Null))
        }
    };
    let refused = json!("bench_open_owner_only");
    let wrong = hangar_bench::open_key("outra-senha");
    // O vínculo com outra máquina é a primeira recusa depois da bancada: chegar nela prova que o pedido passou.
    let open = json!({"name": "b", "cwd": "/w", "provider": "claude", "headless": true, "bench_env": "user_no_memory", "creator": "lab::pai", "link": true});
    for headers in [&[][..], &[("x-hangar-key", "k1"), ("x-hangar-session", "pm")], &[(hangar_bench::OPEN_KEY_HEADER, wrong.as_str())]] {
        let (status, body) = send("/api/sessions", headers, &open).await;
        assert_eq!((status, code(&body)), (403, &refused), "{headers:?}: {body}");
    }
    let mut elsewhere = open.clone();
    elsewhere["machine"] = json!("lab");
    assert_eq!(code(&send("/api/sessions", &[], &elsewhere).await.1), &refused, "nem para outra máquina");
    let key = hangar_bench::open_key(OWNER);
    let (status, body) = send("/api/sessions", &[(hangar_bench::OPEN_KEY_HEADER, key.as_str())], &open).await;
    assert_eq!((status, code(&body)), (400, &json!("erro_link_remoto")), "{body}");

    for path in ["/api/bench/runs", "/api/bench/duels", "/api/bench/requests"] {
        let (status, body) = send(path, &[("x-hangar-session", "pm")], &f.body).await;
        assert_eq!((status, code(&body)), (403, &refused), "{path}: {body}");
    }
    let (_, overview) = f.call(reqwest::Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((&overview["active"], &overview["runs"]), (&Value::Null, &json!([])), "nenhuma rodada começou");
    let (status, started) = send("/api/bench/runs", &[], &f.body).await;
    assert_eq!(status, 202, "a tela do dono segue começando: {started}");
    let run_id = started["run_id"].as_str().unwrap();
    f.call(reqwest::Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await;
    f.stopped(run_id).await;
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
    assert_eq!((status, &listed["competitors"][0]["id"], &listed["competitors"][0]["ran"]), (200, &json!("demo-a"), &json!(false)), "{listed}");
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

/// Novo competidor e rodar só parte pelas rotas: o competidor criado entra no arquivo da bancada (com a cópia do de
/// antes ao lado), o nome repetido é recusado, o que nunca rodou sai; estimativa e rodada aceitam os casos escolhidos.
#[tokio::test(flavor = "multi_thread")]
async fn a_competitor_is_added_and_removed_and_a_run_takes_only_the_chosen_cases() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let root = f._dir.path().join("bench");
    std::fs::create_dir_all(&root).unwrap();
    let original = "# lista escrita à mão\n";
    std::fs::write(root.join("competitors.toml"), original).unwrap();
    let new = json!({"harness": "claude", "model": "modelo-teste", "effort": "high", "name": "Claude Code · Modelo Teste"});
    assert_eq!(f.call(Method::POST, "/api/bench/competitors", false, Some(&new)).await.0 / 100, 4, "só o dono");
    let (status, made) = f.call(Method::POST, "/api/bench/competitors", true, Some(&new)).await;
    assert_eq!((status, &made["id"]), (201, &json!("claude-code-modelo-teste")), "{made}");
    assert_eq!(std::fs::read_to_string(root.join("competitors.toml.original")).unwrap(), original);
    let (status, listed) = f.call(Method::GET, "/api/bench/competitors", true, None).await;
    assert_eq!((status, &listed["competitors"][0]["id"], &listed["competitors"][0]["ran"]), (200, &made["id"], &json!(false)), "{listed}");
    let (status, again) = f.call(Method::POST, "/api/bench/competitors", true, Some(&new)).await;
    assert_eq!((status, code(&again)), (409, &json!("bench_competitor_exists")));
    let (status, bad) = f.call(Method::POST, "/api/bench/competitors", true, Some(&json!({"harness": "pi", "model": "m", "name": "x"}))).await;
    assert_eq!((status, code(&bad)), (400, &json!("bench_invalid_request")));
    assert_eq!(f.call(Method::DELETE, "/api/bench/competitors/claude-code-modelo-teste", true, None).await.0, 200);
    let (status, gone) = f.call(Method::DELETE, "/api/bench/competitors/claude-code-modelo-teste", true, None).await;
    assert_eq!((status, code(&gone)), (404, &json!("bench_not_found")));
    assert_eq!(f.call(Method::PUT, "/api/bench/competitors/x", true, None).await.0, 405);
    let change = json!({"harness": "claude", "model": "modelo-teste", "model_label": "Modelo Teste", "effort": "high", "account": null, "account_label": null, "from": null});
    let (status, made) = f.call(Method::POST, "/api/bench/competitors/variant", true, Some(&change)).await;
    assert_eq!((status, &made["name"], &made["created"]), (200, &json!("Claude Code · Modelo Teste"), &json!(true)), "{made}");
    let (status, same) = f.call(Method::POST, "/api/bench/competitors/variant", true, Some(&change)).await;
    assert_eq!((status, &same["id"], &same["created"]), (200, &made["id"], &json!(false)), "{same}");
    let (status, unknown) = f.call(Method::POST, "/api/bench/runs/nada/competitors/demo-a/retry", true, None).await;
    assert_eq!((status, code(&unknown)), (404, &json!("bench_run_not_found")));

    let mut estimate = f.body.clone();
    estimate.as_object_mut().unwrap().remove("request_id");
    estimate["cases"] = json!(["DEMO-2"]);
    let (status, forecast) = f.call(Method::POST, "/api/bench/estimate", true, Some(&estimate)).await;
    assert_eq!((status, &forecast["cases"], &forecast["executions"]), (200, &json!(1), &json!(2)), "{forecast}");
    let mut start = f.body.clone();
    start["cases"] = json!(["DEMO-2"]);
    let (status, started) = f.call(Method::POST, "/api/bench/runs", true, Some(&start)).await;
    assert_eq!(status, 202, "{started}");
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    let (_, overview) = f.call(Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((&overview["active"]["cases"], &overview["active"]["total"]), (&json!(["DEMO-2"]), &json!(2)), "{overview}");
    for action in ["retry", "drop"] {
        let (status, refused) = f.call(Method::POST, &format!("/api/bench/runs/{run_id}/competitors/demo-a/{action}"), true, None).await;
        assert_eq!((status, code(&refused)), (409, &json!("bench_competitor_not_paused")), "{refused}");
    }
    let file = percent(f.body["competitors_file"].as_str().unwrap());
    let (status, ran) = f.call(Method::DELETE, &format!("/api/bench/competitors/demo-a?file={file}"), true, None).await;
    assert_eq!((status, code(&ran)), (409, &json!("bench_competitor_ran")));
    // Duas execuções curtas da demonstração podem acabar antes do Parar.
    if f.call(Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await.0 == 202 {
        f.stopped(&run_id).await;
    }
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

const SOMA_TEST: &str = r#"{
  echo '<testsuites><testsuite name="t">'
  if [ "$(cat soma.txt)" = certo ]; then echo '<testcase classname="loja.soma" name="t1"/>'; else echo '<testcase classname="loja.soma" name="t1"><failure message="x"/></testcase>'; fi
  echo '</testsuite></testsuites>'
} > "$1"
"#;

/// A aba Casos pelas rotas: a lista da suíte, Manter, Tirar teste e "Ver teste e pedido"; o caso escrito na tela é
/// conferido numa tarefa do servidor (202 e estado relido) e só então gravado na suíte. Nenhum agente roda.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_cases_routes_list_review_check_and_save_a_written_case() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let suite = std::path::PathBuf::from(f.body["suite"].as_str().unwrap());
    let query = format!("suite={}", percent(&suite.to_string_lossy()));
    let (status, listing) = f.call(Method::GET, &format!("/api/bench/suites/cases?{query}"), true, None).await;
    assert_eq!((status, listing["cases"].as_array().map(Vec::len), &listing["run"], &listing["review"]), (200, Some(6), &Value::Null, &json!([])), "{listing}");
    assert_eq!(f.call(Method::GET, &format!("/api/bench/suites/cases?{query}"), false, None).await.0 / 100, 4, "só o dono");
    assert_eq!(f.call(Method::GET, "/api/bench/suites/cases", true, None).await.0, 400);
    let item = |test: &str| json!({"suite": suite, "case": "DEMO-1", "test": test});
    let (status, kept) = f.call(Method::POST, "/api/bench/suites/cases/keep", true, Some(&item("loja.demo_1::t1"))).await;
    assert_eq!((status, &kept["kept"]), (200, &json!(true)));
    let (status, dropped) = f.call(Method::POST, "/api/bench/suites/cases/drop-test", true, Some(&item("loja.demo_1::t2"))).await;
    assert_eq!((status, &dropped["removed"]), (200, &json!(["loja.demo_1::t2"])), "{dropped}");
    assert!(std::fs::read_to_string(suite.join("cases").join("DEMO-1").join("review.log")).unwrap().contains("tirado loja.demo_1::t2"));
    let (status, missing) = f.call(Method::POST, "/api/bench/suites/cases/drop-test", true, Some(&item("loja.demo_1::t2"))).await;
    assert_eq!((status, code(&missing)), (404, &json!("bench_not_found")));
    let (status, detail) = f.call(Method::GET, &format!("/api/bench/suites/case?{query}&case=DEMO-1"), true, None).await;
    assert_eq!((status, &detail["hidden"][0]["path"]), (200, &json!("tests/check.sh")));

    let clone = std::path::PathBuf::from(f.body["repos"]["loja"].as_str().unwrap());
    let base = git(&clone, &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(clone.join("tests")).unwrap();
    std::fs::write(clone.join("tests").join("soma.sh"), SOMA_TEST).unwrap();
    std::fs::write(clone.join("soma.txt"), "certo\n").unwrap();
    git(&clone, &["add", "-A"]);
    git(&clone, &["commit", "-q", "-m", "solucao"]);
    std::fs::write(suite.join("generator.toml"), "format = 1\n[repos.loja]\n[[repos.loja.grade]]\ntests = [\"tests/*.sh\"]\ncommand = \"sh {tests} {junit}\"\n").unwrap();
    let written = json!({"suite": suite, "repo": "loja", "clone": clone, "base_commit": base, "category": "back", "prompt": "# Soma\n\nGrave certo em soma.txt.",
        "tests": ["tests/soma.sh"], "solution_commit": "HEAD", "id": "ESCRITO-1"});
    let mut ended = f.service.check_ended();
    let (status, started) = f.call(Method::POST, "/api/bench/cases/check", true, Some(&written)).await;
    assert_eq!(status, 202, "{started}");
    let check_id = started["check_id"].as_str().unwrap().to_owned();
    tokio::time::timeout(Duration::from_secs(120), ended.wait_for(|id| id.as_deref() == Some(check_id.as_str()))).await.expect("a conferência terminou").unwrap();
    let (status, check) = f.call(Method::GET, "/api/bench/cases/check", true, None).await;
    assert_eq!((status, &check["check_id"], &check["state"], &check["result"]["new"]), (200, &json!(check_id), &json!("passed"), &json!(["loja.soma::t1"])), "{check}");
    assert_eq!(f.call(Method::GET, &format!("/api/bench/cases/check/{check_id}"), true, None).await, (200, check));
    let save = json!({"check_id": check_id});
    let (status, saved) = f.call(Method::POST, "/api/bench/cases", true, Some(&save)).await;
    assert_eq!((status, &saved["state"]), (201, &json!("saved")), "{saved}");
    assert_eq!(f.call(Method::POST, "/api/bench/cases", true, Some(&save)).await, (201, saved), "o segundo clique");
    let (_, listing) = f.call(Method::GET, &format!("/api/bench/suites/cases?{query}"), true, None).await;
    assert!(listing["cases"].as_array().unwrap().iter().any(|case| case["id"] == "ESCRITO-1" && case["state"] == "approved"), "{listing}");
    let (status, unknown) = f.call(Method::POST, "/api/bench/cases", true, Some(&json!({"check_id": "chk-nada"}))).await;
    assert_eq!((status, code(&unknown)), (404, &json!("bench_not_found")));
    let (status, invalid) = f.call(Method::POST, "/api/bench/cases/check", true, Some(&json!({"suite": suite, "repo": "loja", "base_commit": "x", "prompt": "", "tests": [], "solution_commit": "y"}))).await;
    assert_eq!((status, code(&invalid)), (400, &json!("bench_invalid_request")));
}

/// Tirar um teste com a rodada da suíte por terminar: 409 com o id dela, andando e depois de parada com execução sem
/// registro, e o caso fica como estava.
#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_test_is_refused_while_the_suite_run_is_unfinished() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let suite = std::path::PathBuf::from(f.body["suite"].as_str().unwrap());
    let case_file = suite.join("cases").join("DEMO-1").join("case.toml");
    let before = std::fs::read_to_string(&case_file).unwrap();
    let (status, started) = f.call(Method::POST, "/api/bench/runs", true, Some(&f.body)).await;
    assert_eq!(status, 202, "{started}");
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    let item = json!({"suite": suite, "case": "DEMO-1", "test": "loja.demo_1::t2"});
    let (status, refused) = f.call(Method::POST, "/api/bench/suites/cases/drop-test", true, Some(&item)).await;
    assert_eq!((status, code(&refused), &refused["detail"]["params"]["run_id"]), (409, &json!("bench_case_run_unfinished"), &json!(run_id)), "{refused}");
    assert_eq!(f.call(Method::POST, &format!("/api/bench/runs/{run_id}/stop"), true, None).await.0, 202);
    f.stopped(&run_id).await;
    let (status, refused) = f.call(Method::POST, "/api/bench/suites/cases/drop-test", true, Some(&item)).await;
    assert_eq!((status, code(&refused)), (409, &json!("bench_case_run_unfinished")), "parada com execução sem registro: {refused}");
    assert_eq!(std::fs::read_to_string(&case_file).unwrap(), before);
}

fn percent(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

/// O duelo de layout pelas rotas, do começo ao ranking, com os quatro agentes simulados e um pedido: seis duelos.
#[tokio::test(flavor = "multi_thread")]
async fn a_layout_duel_is_created_voted_blind_revealed_and_ranked() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let (demo, root) = (f._dir.path().join("demo"), f._dir.path().join("bench"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(demo.join("duel-competitors.toml"), root.join("competitors.toml")).unwrap();
    let start = json!({"request_id": "duelo-1", "competitors": ["demo-a", "demo-b", "demo-c", "demo-d"], "asks": ["duel-pricing"]});
    for (method, path, body) in [(Method::POST, "/api/bench/duels", Some(&start)), (Method::GET, "/api/bench/duels/ranking", None), (Method::GET, "/api/bench/duels/x/pages/y", None)] {
        assert!(matches!(f.call(method, path, false, body).await.0, 401 | 403), "{path}: só o dono");
    }
    let (status, started) = f.call(Method::POST, "/api/bench/duels", true, Some(&start)).await;
    assert_eq!(status, 202, "{started}");
    let run_id = started["run_id"].as_str().unwrap().to_owned();
    f.ended(&run_id, hangar_bench::Phase::Done).await;

    let base = format!("/api/bench/duels/{run_id}");
    let (status, duel) = f.call(Method::GET, &base, true, None).await;
    assert_eq!((status, &duel["stage"], &duel["total"], &duel["results"], &duel["again"]), (200, &json!("voting"), &json!(6), &Value::Null, &json!(false)), "{duel}");
    assert!(!duel.to_string().contains("demo-") && !duel.to_string().contains("demonstração"), "nada diz de quem é cada página: {duel}");
    let (status, hidden) = f.call(Method::GET, &format!("/api/bench/runs/{run_id}/execs/duel-pricing__demo-a"), true, None).await;
    assert_eq!((status, code(&hidden)), (409, &json!("bench_duel_blind")));

    let page = duel["asks"][0]["pages"][0].as_str().unwrap();
    let response = reqwest::Client::new().get(format!("{}{base}/pages/{page}", f.base)).bearer_auth(OWNER).send().await.unwrap();
    let header = |name: &str| response.headers()[name].to_str().unwrap().to_owned();
    assert_eq!((header("content-type"), header("content-security-policy")), ("text/plain; charset=utf-8".to_owned(), "sandbox".to_owned()));
    assert!(response.text().await.unwrap().contains("<h1>Página de preços</h1>"));
    for query in ["width=500", "width=390&top=1", "top=1"] {
        assert_eq!(f.call(Method::GET, &format!("{base}/pages/{page}/shot?{query}"), true, None).await.0, 400, "{query}");
    }

    let votes: Vec<String> = duel["matches"].as_array().unwrap().iter().map(|pair| format!("{base}/votes/{}", pair["id"].as_str().unwrap())).collect();
    let choice = |side: &str| json!({"choice": side});
    let (status, voted) = f.call(Method::PUT, &votes[0], true, Some(&choice("a"))).await;
    assert_eq!((status, &voted["voted"]), (200, &json!(1)));
    let (status, conflict) = f.call(Method::PUT, &votes[0], true, Some(&choice("b"))).await;
    assert_eq!((status, code(&conflict), &conflict["detail"]["params"]["duel"]), (409, &json!("bench_duel_vote_conflict"), &voted));
    let (status, undone) = f.call(Method::DELETE, &votes[0], true, None).await;
    assert_eq!((status, &undone["voted"]), (200, &json!(0)));
    let (status, missing) = f.call(Method::POST, &format!("{base}/reveal"), true, None).await;
    assert_eq!((status, code(&missing), &missing["detail"]["params"]["missing"]), (409, &json!("bench_duel_votes_missing"), &json!(6)));
    for vote in &votes {
        assert_eq!(f.call(Method::PUT, vote, true, Some(&choice("tie"))).await.0, 200);
    }
    let (status, revealed) = f.call(Method::POST, &format!("{base}/reveal"), true, None).await;
    assert_eq!((status, &revealed["stage"], revealed["results"].as_array().map(Vec::len)), (200, &json!("revealed"), Some(4)), "{revealed}");
    let (status, stale) = f.call(Method::POST, &format!("{base}/restart"), true, Some(&json!({"revision": 1}))).await;
    assert_eq!((status, code(&stale)), (409, &json!("bench_duel_stale")));

    let (status, ranking) = f.call(Method::GET, "/api/bench/duels/ranking", true, None).await;
    assert_eq!((status, ranking["votes"].as_u64().is_some_and(|votes| votes > 0)), (200, true), "{ranking}");
    let (_, overview) = f.call(Method::GET, "/api/bench/overview", true, None).await;
    assert_eq!((&overview["runs"], &overview["duels"][0]["run_id"], &overview["duels"][0]["stage"]), (&json!([]), &json!(run_id), &json!("revealed")), "{overview}");
    let (status, again) = f.call(Method::POST, &format!("{base}/restart"), true, Some(&json!({"revision": revealed["revision"]}))).await;
    assert_eq!((status, &again["stage"], &again["voted"], &again["again"]), (200, &json!("voting"), &json!(0), &json!(true)), "{again}");
}

/// O Continuar aceita o teto novo; campo desconhecido é recusado antes de procurar a rodada, e sem corpo segue valendo.
#[tokio::test(flavor = "multi_thread")]
async fn continue_takes_an_optional_new_cap() {
    let f = Fixture::start().await;
    use reqwest::Method;
    let (status, body) = f.call(Method::POST, "/api/bench/runs/nada/continue", true, Some(&json!({"teto": 1}))).await;
    assert_eq!((status, code(&body)), (400, &json!("bench_invalid_request")), "{body}");
    let (status, body) = f.call(Method::POST, "/api/bench/runs/nada/continue", true, Some(&json!({"max_usd": 10.0}))).await;
    assert_eq!((status, code(&body)), (404, &json!("bench_run_not_found")), "{body}");
    let (status, body) = f.call(Method::POST, "/api/bench/runs/nada/continue", true, None).await;
    assert_eq!((status, code(&body)), (404, &json!("bench_run_not_found")), "{body}");
}
