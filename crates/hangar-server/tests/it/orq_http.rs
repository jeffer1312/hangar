//! Rotas HTTP da orquestração (`/api/orquestracao/politica`, `/api/sessions/*/orq*`,
//! `/api/orq/*/conductor`, `/api/orq/*/panel`, provider `orq` na lista/SSE/recusas).
//! Portado de `backend/tests/{test_orq_api,test_orq_conductor_panel,test_orq_provider}.py`.

use axum::{body::{Body, to_bytes}, extract::Request, response::IntoResponse, routing::any};
use futures_util::StreamExt;
use hangar_server::{
    list::{bridge::{ListBridge, ListEnv, parse_dirs}, facts::FactsClient, mux::Mux, procs::SystemProcs},
    orchestration::{self as orq, plan, roles, runs},
    routes::AppState,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower_service::Service;

struct OrqHttp {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    base: PathBuf,
    rules: PathBuf,
    policy: PathBuf,
    sidecars: PathBuf,
    mux: PathBuf,
    env: BTreeMap<String, String>,
    dirs: Value,
    public: bool,
    poll_panel: bool,
    comecar_seq: usize,
    deliveries: Vec<Value>,
    sent: Vec<(String, String)>,
}

impl OrqHttp {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let home = root.join("home");
        let base = home.join(".claude");
        let pair = base.join(".hangar-pair");
        std::fs::create_dir_all(&pair).unwrap();
        let rules = pair.join("regras-g1.md");
        let policy = home.join(".hangar/orquestracao-contas.md");
        let account = home.join(".claude-200-01");
        std::fs::create_dir_all(&account).unwrap();
        std::fs::write(
            account.join(".hangar-models.json"),
            json!({"ts": runs::now(), "resp": {"models": [{"id": "opus[1m]"}, {"id": "sonnet"}]}}).to_string(),
        )
        .unwrap();
        let kimi = home.join(".kimi-code");
        std::fs::create_dir_all(&kimi).unwrap();
        std::fs::write(
            kimi.join("config.toml"),
            "[providers.apikey]\ntype=\"kimi\"\napi_key=\"synthetic\"\nbase_url=\"https://example.invalid\"\n[models.\"apikey/k3\"]\nmodel=\"k3\"\nprovider=\"apikey\"\n",
        )
        .unwrap();
        let sidecars = home.join(".hangar/claude-headless");
        std::fs::create_dir_all(&sidecars).unwrap();
        for (idx, name) in ["arb", "exec", "solta"].iter().enumerate() {
            std::fs::write(
                sidecars.join(format!("{name}.json")),
                json!({
                    "name": name, "session_id": format!("fixture-{name}"), "key": format!("key-{name}"),
                    "cwd": root, "last_activity": (idx + 1) as f64
                })
                .to_string(),
            )
            .unwrap();
        }
        for (name, peer) in [("exec", "arb"), ("arb", "exec")] {
            std::fs::write(pair.join(format!("{name}.json")), json!({"gid": "g1", "peers": [peer]}).to_string()).unwrap();
        }
        let account_programs = root.join("account-programs");
        std::fs::create_dir_all(&account_programs).unwrap();
        #[cfg(unix)]
        let mux = {
            let p = root.join("no-tmux");
            crate::write_executable(&p, "#!/bin/sh\necho 'no server running' >&2\nexit 1\n");
            p
        };
        #[cfg(windows)]
        let mux = {
            let p = root.join("no-tmux.cmd");
            std::fs::write(&p, "@echo no server running 1>&2\r\n@exit /b 1\r\n").unwrap();
            p
        };

        let mut env = BTreeMap::new();
        env.insert("HOME".into(), home.display().to_string());
        env.insert("USERPROFILE".into(), home.display().to_string());
        env.insert("PATH".into(), account_programs.display().to_string());
        env.insert("CP_CLAUDE_CONFIG_DIRS".into(), format!("Rafael:{}", account.display()));

        let dirs = json!({
            "home": home,
            "claude": base,
            "codex_home": home.join(".codex"),
            "pi_sessions": home.join(".pi/sessions"),
            "omp_config": home.join(".omp"),
            "omp_agent": home.join(".omp/agent"),
            "kimi_home": kimi,
        });

        Self {
            _tmp: tmp, root, home, base, rules, policy, sidecars, mux, env, dirs,
            public: false, poll_panel: false, comecar_seq: 0, deliveries: Vec::new(), sent: Vec::new(),
        }
    }

    fn req<'a>(
        &'a mut self,
        method: &'a str,
        path: &'a str,
        body: Option<Value>,
        authenticated: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = (u16, Value)> + 'a>> {
        Box::pin(async move {
        hangar_server::transcript::set_orq_parser(orq::timeline::parse_obj);
        let deliveries = Arc::new(Mutex::new(Vec::<Value>::new()));
        let saved = deliveries.clone();
        let upstream = axum::Router::new().fallback(any(move |req: Request| {
            let saved = saved.clone();
            async move {
                let p = req.uri().path().to_owned();
                let m = req.method().to_string();
                let bytes = to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                let b: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                saved.lock().unwrap().push(json!({"method": m, "path": p, "body": b}));
                axum::http::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ok":true,"delivered":true}"#))
                    .unwrap()
                    .into_response()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let _addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, upstream).await });

        let mut state = AppState::new(hangar_server::config::Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            internal_secret: "fixture-internal".into(),
            auth_token: "fixture-owner".into(),
            log_path: None,
            trusted: hangar_server::auth::TrustedHosts::parse("127.0.0.1"),
        });
        state.accounts.env = hangar_server::accounts::environment::AccountEnvironment::from_map(self.env.clone());
        state.groups = None;
        let mux_str = self.mux.display().to_string();
        let list_env = ListEnv {
            mux: Mux::with_program(&mux_str, Duration::from_secs(2)),
            capture_program: mux_str.clone().into(),
            procs: Arc::new(SystemProcs::default()),
            dirs: parse_dirs(&self.dirs.to_string()),
        };
        state.list = Arc::new(ListBridge::new(list_env, FactsClient::new()));
        state.side.locate = Arc::new(hangar_server::locate::ListLocate { list: state.list.clone() });

        let sink = crate::sink::Sink::default();
        if method == "POST" && path.ends_with("/orq/comecar") {
            self.comecar_seq += 1;
            let runtime_dir = self.home.join(format!(".hangar/prova-runtime-{}", self.comecar_seq));
            std::fs::create_dir_all(&runtime_dir).unwrap();
            let registry = Arc::new(crate::sink::registry().await);
            let mut names: Vec<String> = std::fs::read_dir(&self.sidecars)
                .unwrap()
                .filter_map(|e| e.ok()?.path().file_stem()?.to_str().map(str::to_owned))
                .collect();
            names.sort();
            for name in &names {
                sink.open(&registry, &runtime_dir, name).await;
            }
            state.state.runtime.set(registry).ok().unwrap();
        }

        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
            .unwrap();
        let state = Arc::new(state);
        let response = if self.public {
            request.extensions_mut().insert(axum::extract::ConnectInfo("127.0.0.1:5000".parse::<std::net::SocketAddr>().unwrap()));
            request.headers_mut().insert("x-forwarded-for", "198.51.100.80".parse().unwrap());
            if authenticated {
                request.headers_mut().insert("authorization", "Bearer fixture-owner".parse().unwrap());
            }
            let st = state.clone();
            let mut router = tokio::task::spawn_blocking(move || hangar_server::routes::router(st)).await.unwrap();
            Box::pin(router.call(request)).await.unwrap()
        } else {
            orq::serve(&state, request).await
        };

        let status = response.status().as_u16();
        let state_only = path.ends_with("/events");
        let parsed: Value = if state_only && status == 200 {
            let mut stream = response.into_body().into_data_stream();
            tokio::time::timeout(Duration::from_secs(5), async {
                let mut frames = String::new();
                while let Some(chunk) = stream.next().await {
                    frames.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
                    let norm = frames.replace("\r\n", "\n");
                    for frame in norm.split("\n\n") {
                        if frame.starts_with("event: state\n") {
                            if let Some(data) = frame.lines().find_map(|l| l.strip_prefix("data: ")) {
                                return serde_json::from_str::<Value>(data).unwrap();
                            }
                        }
                    }
                }
                panic!("SSE terminou sem publicar estado");
            })
            .await
            .unwrap()
        } else {
            let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024).await.unwrap();
            if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() }
        };

        let final_body = if self.poll_panel && status == 200 {
            let first = parsed;
            let second = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let req = Request::builder().uri(path).body(Body::empty()).unwrap();
                    let resp = orq::serve(&state, req).await;
                    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
                    let v: Value = serde_json::from_slice(&bytes).unwrap();
                    if !v["consumption"].is_null() {
                        return v;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            json!({"first": first, "second": second})
        } else {
            parsed
        };

        server.abort();
        let mut out_deliv = deliveries.lock().unwrap().clone();
        for (name, text) in sink.order() {
            out_deliv.push(json!({"method": "POST", "path": format!("/api/sessions/{name}/input"), "body": {"text": text}}));
            self.sent.push((name, text));
        }
        self.deliveries.extend(out_deliv);
        (status, final_body)
        })
    }

    async fn get(&mut self, path: &str) -> (u16, Value) { self.req("GET", path, None, true).await }
    async fn put(&mut self, path: &str, body: Value) -> (u16, Value) { self.req("PUT", path, Some(body), true).await }
    async fn post(&mut self, path: &str, body: Value) -> (u16, Value) { self.req("POST", path, Some(body), true).await }
    async fn delete(&mut self, path: &str, body: Option<Value>) -> (u16, Value) { self.req("DELETE", path, body, true).await }
}

// =========================================================================
// test_orq_api.py
// =========================================================================

#[tokio::test]
async fn api_policy_put_get_conflicts_and_disable() {
    let mut cli = OrqHttp::new();
    let (st, body) = cli.get("/api/orquestracao/politica").await;
    assert_eq!(st, 200);
    assert_eq!(body["politica"], json!([]));
    assert_eq!(body["inventario"].as_array().unwrap().len(), 2);

    let (st, _) = cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "modelos": ["opus[1m]"], "trocar": false, "mtime": 0.0})).await;
    assert_eq!(st, 200);
    let (_, got) = cli.get("/api/orquestracao/politica").await;
    assert_eq!(got["politica"][0]["conta"], "200-01");
    assert_eq!(got["politica"][0]["modelos"], json!(["opus[1m]"]));
    assert_eq!(got["politica"][0]["trocar"], false);
    assert!(std::fs::read_to_string(&cli.policy).unwrap().contains("`apikey` (kimi) — não liberada"));

    let (st, _) = cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "mtime": 0.0})).await;
    assert_eq!(st, 409);
    let mt = got["mtime"].as_f64().unwrap();
    let (st, err) = cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "modelos": ["gpt"], "mtime": mt})).await;
    assert_eq!(st, 400);
    assert_eq!(err["detail"]["code"], "erro_orq_modelo_desconhecido");
    let (_, err2) = cli.put("/api/orquestracao/politica/nada", json!({"provider": "claude", "mtime": mt})).await;
    assert_eq!(err2["detail"]["code"], "erro_orq_conta_desconhecida");

    let (st, _) = cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "ligada": false, "mtime": mt})).await;
    assert_eq!(st, 200);
    assert_eq!(cli.get("/api/orquestracao/politica").await.1["politica"], json!([]));
}

#[tokio::test]
async fn api_role_post_saves_without_waking_arbiter_and_validates() {
    let mut cli = OrqHttp::new();
    let (st, solta) = cli.get("/api/sessions/solta/orq").await;
    assert_eq!(st, 200);
    assert!(solta["gid"].as_str().unwrap().starts_with("draft-"));
    assert_eq!(solta["papeis"], json!([]));
    assert_eq!(solta["grouped"], false);
    assert_eq!(solta["session_prefix"], "solta");

    let (st, exec) = cli.get("/api/sessions/exec/orq").await;
    assert_eq!(st, 200);
    assert_eq!(exec["papeis"], json!([]));
    assert!(exec["arbitro"].is_null());

    assert_eq!(cli.put("/api/orquestracao/politica/apikey", json!({"provider": "kimi", "mtime": 0.0})).await.0, 200);
    let (st, err) = cli.post("/api/sessions/exec/orq/papel", json!({
        "papel": "executor", "sessao": "exe*", "provider": "claude", "conta": "200-01",
        "modelo": "opus[1m]", "esforco": "medium", "mtime": 0.0
    })).await;
    assert_eq!(st, 400);
    assert_eq!(err["detail"]["code"], "erro_orq_conta_nao_liberada");

    let mt0 = cli.get("/api/orquestracao/politica").await.1["mtime"].as_f64().unwrap();
    cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "mtime": mt0})).await;

    let (st, r1) = cli.post("/api/sessions/exec/orq/papel", json!({
        "papel": "árbitro", "sessao": "arb", "provider": "claude", "conta": "200-01",
        "modelo": "opus[1m]", "esforco": "high", "mtime": 0.0
    })).await;
    assert_eq!(st, 200);
    assert_eq!(r1["aviso"], "proxima_sessao");
    assert!(r1["arbitro"].is_null());

    let mt = r1["mtime"].as_f64().unwrap();
    let (st, r2) = cli.post("/api/sessions/exec/orq/papel", json!({
        "papel": "executor", "sessao": "exe*", "provider": "claude", "conta": "200-01",
        "modelo": "opus[1m]", "esforco": "medium", "mtime": mt
    })).await;
    assert_eq!(st, 200);
    assert_eq!(r2["aviso"], "proxima_sessao");
    assert!(cli.sent.is_empty());

    let (_, got) = cli.get("/api/sessions/exec/orq").await;
    let ex = got["papeis"].as_array().unwrap().iter().find(|p| p["papel"] == "executor").unwrap();
    assert_eq!(ex["viva"], "exec");
    assert!(ex["id_cota"].as_str().unwrap().starts_with("claude:"));
    assert_eq!(got["arbitro"], "arb");

    assert_eq!(cli.post("/api/sessions/exec/orq/papel", json!({"papel": "executor", "provider": "claude", "conta": "200-01", "mtime": 0.0})).await.0, 409);
    let (st, bad) = cli.post("/api/sessions/exec/orq/papel", json!({"papel": "x|y", "provider": "claude", "conta": "200-01", "mtime": got["mtime"]})).await;
    assert_eq!(st, 400);
    assert_eq!(bad["detail"]["code"], "erro_orq_celula_invalida");

    // Actual group remains readable without headless identity file.
    std::fs::remove_file(cli.sidecars.join("exec.json")).unwrap();
    let (st, no_id) = cli.get("/api/sessions/exec/orq").await;
    assert_eq!(st, 200);
    assert_eq!(no_id["grouped"], true);
    assert_eq!(no_id["gid"], "g1");
    assert!(no_id["session_identity"].is_null());
}

#[tokio::test]
async fn api_comecar_rotation_delete_opening_validation_and_readonly_refusal() {
    let mut cli = OrqHttp::new();
    std::fs::write(cli.base.join("engines.json"), json!({"m1": {"api_key": "synthetic", "base_url": "https://example.invalid"}}).to_string()).unwrap();
    let mt0 = cli.get("/api/orquestracao/politica").await.1["mtime"].as_f64().unwrap();
    let mt1 = cli.put("/api/orquestracao/politica/200-01", json!({"provider": "claude", "mtime": mt0})).await.1["mtime"].as_f64().unwrap();
    cli.put("/api/orquestracao/politica/apikey", json!({"provider": "kimi", "mtime": mt1})).await;

    let r_arb = cli.post("/api/sessions/exec/orq/papel", json!({
        "papel": "árbitro", "sessao": "arb", "provider": "claude", "conta": "200-01",
        "modelo": "opus[1m]", "esforco": "high", "mtime": 0.0
    })).await.1;

    // Começar sem plano -> planner entregue à própria sessão.
    let (st, started) = cli.post("/api/sessions/exec/orq/comecar", json!({})).await;
    assert_eq!(st, 200, "{started}");
    assert_eq!(started["fase"], "planner");
    let (target, text) = cli.sent.last().unwrap();
    assert_eq!(target, "exec");
    assert!(text.contains("PLANEJADORA") && text.contains("orquestrar") && text.contains("regras-g1.md"));

    // Com plano carimbado -> arbiter.
    assert!(std::process::Command::new("git").args(["init", "-q"]).arg(&cli.root).status().unwrap().success());
    let body = "# Plano\n\n### Task 1: x\n- [ ] **Step 1: y**\n";
    let p1 = cli.root.join("p1.orq.md");
    std::fs::write(&p1, format!("Preparado: hoje · sha {}\n{body}", plan::sha(body))).unwrap();
    assert_eq!(cli.get("/api/sessions/exec/orq").await.1["prontidao"]["phase"], "arbiter");
    let (st, started2) = cli.post("/api/sessions/exec/orq/comecar", json!({})).await;
    assert_eq!(st, 200, "{started2}");
    assert_eq!(started2["fase"], "arbiter");
    let (_, text2) = cli.sent.last().unwrap();
    assert!(text2.contains("ÁRBITRO") && text2.contains(&p1.display().to_string()));

    // Opening options saved + refusals match creation contract.
    let (st, r_ex) = cli.post("/api/sessions/exec/orq/papel", json!({
        "papel": "executor", "sessao": "exe*", "provider": "claude", "conta": "200-01",
        "modelo": "opus[1m]", "esforco": "medium", "mtime": r_arb["mtime"],
        "headless": true, "permissao": "bypassPermissions", "jev": true
    })).await;
    assert_eq!(st, 200, "{r_ex}");
    let mt = r_ex["mtime"].as_f64().unwrap();
    for (extra, code) in [
        (json!({"provider": "kimi", "conta": "apikey", "modelo": "apikey/k3", "headless": true}), "erro_orq_headless_provider"),
        (json!({"motor": "nao-existe"}), "erro_motor_invalido"),
        (json!({"motor": "m1", "subagente": "sonnet"}), "erro_subagente_so_claude"),
        (json!({"permissao": "tudo"}), "erro_permissao_invalida"),
    ] {
        let mut payload = json!({
            "papel": "executor", "sessao": "exe*", "provider": "claude", "conta": "200-01",
            "modelo": "opus[1m]", "esforco": "medium", "mtime": mt
        });
        for (k, v) in extra.as_object().unwrap() {
            payload[k] = v.clone();
        }
        let (st, err) = cli.post("/api/sessions/exec/orq/papel", payload).await;
        assert_eq!(st, 400, "{extra} -> {err}");
        assert_eq!(err["detail"]["code"], code);
    }

    // Batch save never wakes arbiter; rotation DELETE removes only the matching vez.
    let sent_before = cli.sent.len();
    let (st, batch) = cli.post("/api/sessions/exec/orq/papeis", json!({
        "avisar": true, "mtime": mt, "papeis": [
            {"papel": "revisor", "sessao": "rev*", "provider": "claude", "conta": "200-01", "modelo": "opus[1m]", "esforco": "high", "vez": "1"},
            {"papel": "revisor", "sessao": "rev*", "provider": "claude", "conta": "200-01", "modelo": "sonnet", "esforco": "low", "vez": "2"},
            {"papel": "revisor", "sessao": "rev*", "provider": "claude", "conta": "200-01", "modelo": "opus[1m]", "esforco": "medium", "vez": "3"}
        ]
    })).await;
    assert_eq!(st, 200, "{batch}");
    assert_eq!(batch["aviso"], "proxima_sessao");
    assert_eq!(cli.sent.len(), sent_before);

    let (st, after_del) = cli.delete("/api/sessions/exec/orq/papel", Some(json!({"papel": "revisor", "vez": "2", "mtime": batch["mtime"]}))).await;
    assert_eq!(st, 200, "{after_del}");
    let vezes: Vec<&str> = after_del["papeis"].as_array().unwrap().iter()
        .filter(|p| p["papel"] == "revisor")
        .map(|p| p["vez"].as_str().unwrap())
        .collect();
    assert_eq!(vezes, ["1", "3"]);
    assert_eq!(cli.delete("/api/sessions/exec/orq/papel", Some(json!({"papel": "revisor", "vez": "9", "mtime": after_del["mtime"]}))).await.0, 404);

    // Headless + --read-only is refused without touching rules file.
    let txt = std::fs::read_to_string(&cli.rules).unwrap();
    let mut rev = roles::read(&txt).into_iter().find(|r| r.papel == "revisor" && r.vez == "1").unwrap();
    rev.abertura_extra = "--read-only".into();
    let with_ro = roles::write(&txt, &rev).unwrap();
    std::fs::write(&cli.rules, &with_ro).unwrap();
    let got_mt = cli.get("/api/sessions/exec/orq").await.1["mtime"].as_f64().unwrap();
    let (st, err) = cli.post("/api/sessions/exec/orq/papeis", json!({
        "mtime": got_mt, "papeis": [{
            "papel": "revisor", "sessao": "rev*", "provider": "claude", "conta": "200-01",
            "modelo": "opus[1m]", "esforco": "high", "vez": "1", "headless": true
        }]
    })).await;
    assert_eq!(st, 400);
    assert_eq!(err["detail"]["code"], "erro_orq_headless_read_only");
    assert_eq!(std::fs::read_to_string(&cli.rules).unwrap(), with_ro);
}

#[test]
fn plan_find_ignores_code_fence_and_finished_plans() {
    let dir = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new("git").args(["init", "-q"]).arg(dir.path()).status().unwrap().success());
    std::fs::write(dir.path().join("doc.md"), "````md\n```\n### Task 1: x\n```\n### Task 2: y\n````\n").unwrap();
    let done = "### Task 1: x\n- [x] **Step 1: y**\n";
    let done_path = dir.path().join("feito.orq.md");
    std::fs::write(&done_path, format!("Preparado: ontem · sha {}\n{done}", plan::sha(done))).unwrap();
    assert_eq!(plan::find(dir.path()), json!({"finished": done_path}));
    let open_path = dir.path().join("aberto.md");
    std::fs::write(&open_path, "### Task 1: x\n- [ ] **Step 1: y**\n").unwrap();
    assert_eq!(plan::find(dir.path())["path"], open_path.display().to_string());

    let missing = plan::readiness(None, false, true);
    assert!(!missing["problems"].as_array().unwrap().is_empty());
    assert!(plan::kickoff(&missing, "/c/regras.md").contains("confira se já existe"));
}

// =========================================================================
// test_orq_conductor_panel.py
// =========================================================================

#[test]
fn conductor_watchdog_heartbeat_stale_dead_pid_and_systemd_units() {
    let now = 1_790_349_000.0_f64;
    let iso = |delta_s: i64| {
        chrono::DateTime::from_timestamp(now as i64 - delta_s, 0)
            .unwrap()
            .with_timezone(&chrono::Local)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
    };
    let write_hb = |dir: &Path, age_s: i64, pid: u32| {
        std::fs::write(
            dir.join("vigia.json"),
            json!({
                "ts": iso(age_s), "pid": pid, "unit": "vigia-g1", "arbiter": "arb",
                "watching": ["rev1", "arb"], "states": {"rev1": "idle", "arb": "idle"}, "interval_s": 60
            })
            .to_string(),
        )
        .unwrap();
    };
    let unit = json!({"Id": "vigia-g1.service", "ActiveState": "active", "ActiveEnterTimestamp": "@1790348806", "NRestarts": "2"});

    let d1 = tempfile::tempdir().unwrap();
    write_hb(d1.path(), 40, std::process::id());
    let w = runs::watchdog(d1.path(), None, now);
    assert_eq!(w["alive"], true);
    assert_eq!(w["source"], "heartbeat");
    assert_eq!(w["arbiter"], "arb");
    assert_eq!(w["watching"], json!(["rev1", "arb"]));
    assert_eq!(w["unit"], "vigia-g1");

    let d2 = tempfile::tempdir().unwrap();
    write_hb(d2.path(), 151, std::process::id());
    let w2 = runs::watchdog(d2.path(), None, now);
    assert_eq!(w2["alive"], false);
    assert_eq!(w2["last_cycle"], iso(151));

    #[cfg(target_os = "linux")]
    {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead_pid = child.id();
        let _ = child.wait();
        let d3 = tempfile::tempdir().unwrap();
        write_hb(d3.path(), 5, dead_pid);
        assert_eq!(runs::watchdog(d3.path(), None, now)["alive"], false);
    }

    let d4 = tempfile::tempdir().unwrap();
    write_hb(d4.path(), 5, std::process::id());
    let mut inactive = unit.clone();
    inactive["ActiveState"] = json!("inactive");
    let units_map = json!({ d4.path().display().to_string(): inactive });
    let w4 = runs::watchdog(d4.path(), Some(&units_map), now);
    assert_eq!(w4["alive"], false);
    assert_eq!(w4["unit_state"], "inactive");
    assert_eq!(w4["restarts"], 2);

    let d5 = tempfile::tempdir().unwrap();
    let active_map = json!({ d5.path().display().to_string(): unit });
    let w5 = runs::watchdog(d5.path(), Some(&active_map), now);
    assert_eq!(w5["alive"], true);
    assert_eq!(w5["source"], "systemd");
    assert_eq!(w5["unit"], "vigia-g1");
    assert_eq!(w5["watching"], json!([]));

    let d6 = tempfile::tempdir().unwrap();
    assert_eq!(runs::watchdog(d6.path(), Some(&json!({})), now)["source"], "none");
    assert_eq!(runs::watchdog(d6.path(), None, now)["source"], "unavailable");
}

#[tokio::test]
async fn conductor_route_validates_path_without_requiring_events() {
    let mut cli = OrqHttp::new();
    let dir = cli.home.join(".hangar/orq/execução");
    std::fs::create_dir_all(&dir).unwrap();
    let (st, body) = cli.get("/api/orq/execu%C3%A7%C3%A3o/conductor").await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(runs::exec_dir(&cli.home, "execução"), Some(dir.clone()));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    for invalid in ["a:b", "a%5Cb", "a%00b", "ausente"] {
        let (st, err) = cli.get(&format!("/api/orq/{invalid}/conductor")).await;
        assert_eq!(st, 404, "{invalid} -> {err}");
        assert_eq!(err["detail"]["code"], "erro_nao_encontrado");
    }
}

// =========================================================================
// test_orq_provider.py
// =========================================================================

fn seed_provider_run(root: &Path, name: &str, gid: &str, auto: bool, ended: bool) -> PathBuf {
    let d = root.join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("orq.json"), json!({"arbiter": "arb", "repo": root, "auto": auto}).to_string()).unwrap();
    let mut evs = vec![json!({"tipo": "execucao_inicio", "ts": "2026-09-28T10:00:00-03:00", "gid": gid, "plano": "p.md", "branch": "main"})];
    if ended {
        evs.push(json!({"tipo": "execucao_fim", "ts": "2026-09-28T11:00:00-03:00", "resultado": "ok"}));
    }
    std::fs::write(d.join("eventos.jsonl"), evs.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
    let ts_sec = runs::now() as i64 - if name.ends_with("-dead") { 600 } else { 0 };
    let ts = chrono::DateTime::from_timestamp(ts_sec, 0)
        .unwrap()
        .with_timezone(&chrono::Local)
        .to_rfc3339();
    std::fs::write(
        d.join("vigia.json"),
        json!({"ts": ts, "pid": std::process::id(), "interval_s": 60, "arbiter": "arb2"}).to_string(),
    )
    .unwrap();
    d
}

#[tokio::test]
async fn provider_orq_list_activity_events_refusals_and_panels() {
    let mut cli = OrqHttp::new();
    cli.public = true;
    let orq_root = cli.home.join(".hangar/orq");
    std::fs::create_dir_all(&orq_root).unwrap();

    let g1_dir = seed_provider_run(&orq_root, "2026-09-28-g1", "g1", true, false);
    seed_provider_run(&orq_root, "2026-09-28-manual", "manual", false, false);
    let done_dir = seed_provider_run(&orq_root, "2026-09-28-done", "done", true, true);
    seed_provider_run(&orq_root, "2026-09-28-dead", "dead", true, false);
    std::fs::create_dir(orq_root.join("jev-calibracao")).unwrap();

    // Only live auto runs appear in /api/sessions.
    let (st, list) = cli.get("/api/sessions").await;
    assert_eq!(st, 200, "{list}");
    let orqs: Vec<&Value> = list.as_array().unwrap().iter().filter(|r| r["provider"] == "orq").collect();
    assert_eq!(orqs.len(), 1);
    assert_eq!(orqs[0]["name"], "g1-orq");
    assert_eq!(orqs[0]["pair_gid"], "g1");
    assert_eq!(orqs[0]["orq_arbiter"], "arb2");
    assert_eq!(orqs[0]["tracked"], true);
    assert_eq!(orqs[0]["cwd"], orq_root.display().to_string());

    // Activity tracks timeline mtime and advance.lock.
    let tl = g1_dir.join("timeline-2026-09-28-g1.jsonl");
    std::fs::write(&tl, "").unwrap();
    let (_, list2) = cli.get("/api/sessions").await;
    let row = list2.as_array().unwrap().iter().find(|r| r["name"] == "g1-orq").unwrap();
    assert_eq!(row["state"], "working");

    let old_time = std::time::UNIX_EPOCH + Duration::from_secs((runs::now() as u64).saturating_sub(600));
    std::fs::OpenOptions::new().write(true).open(&tl).unwrap().set_modified(old_time).unwrap();
    let (_, list3) = cli.get("/api/sessions").await;
    let row3 = list3.as_array().unwrap().iter().find(|r| r["name"] == "g1-orq").unwrap();
    assert_eq!(row3["state"], "idle");

    std::fs::write(g1_dir.join("advance.lock"), "").unwrap();
    let (_, list4) = cli.get("/api/sessions").await;
    let row4 = list4.as_array().unwrap().iter().find(|r| r["name"] == "g1-orq").unwrap();
    assert_eq!(row4["state"], "working");

    // SSE /events reports working state.
    let (st, ev) = cli.get("/api/sessions/g1-orq/events").await;
    assert_eq!(st, 200, "{ev}");
    assert_eq!(ev["session"], "g1-orq");
    assert_eq!(ev["state"], "working");

    // Refuses input, delete, interrupt with 409 erro_sessao_orq.
    for (method, path, body) in [
        ("POST", "/api/sessions/g1-orq/input", Some(json!({"text": "oi"}))),
        ("DELETE", "/api/sessions/g1-orq", None),
        ("POST", "/api/sessions/g1-orq/interrupt", None),
    ] {
        let (st, err) = cli.req(method, path, body, true).await;
        assert_eq!(st, 409, "{method} {path} -> {err}");
        assert_eq!(err["detail"]["code"], "erro_sessao_orq");
    }

    // Live panel snapshot + parecer path + history panel auth.
    cli.poll_panel = true;
    let (st, panel) = cli.get("/api/sessions/g1-orq/orq/panel").await;
    assert_eq!(st, 200, "{panel}");
    assert!(panel["first"]["consumption"].is_null());
    assert_eq!(panel["second"]["run"], "2026-09-28-g1");
    assert_eq!(panel["second"]["gid"], "g1");
    assert_eq!(panel["second"]["consumption"]["sessions"]["team"], 1);
    assert_eq!(panel["second"]["automation"]["mode"], json!({"jev": "shadow", "regex": "shadow"}));
    cli.poll_panel = false;

    let parecer = cli.root.join("task-4-r1-revisor.md");
    std::fs::write(&parecer, "# parecer\n").unwrap();
    std::fs::write(
        &tl,
        format!(
            "{}\n",
            json!({
                "ts": "2026-09-28T10:05:00-03:00", "kind": "woke", "task": null,
                "text": format!("acordou o árbitro: [decisao] T4: incluir a tela? Parecer: {}", parecer.display())
            })
        ),
    )
    .unwrap();
    let (_, p_dec) = cli.get("/api/sessions/g1-orq/orq/panel").await;
    let expected = if cfg!(windows) { Value::Null } else { json!(parecer) };
    assert_eq!(p_dec["decisions"][0]["parecer"], expected);

    // History panel remains readable after run ends, 404 for missing, 401 unauthenticated.
    let done_name = done_dir.file_name().unwrap().to_string_lossy().into_owned();
    let (st, hist) = cli.get(&format!("/api/orq/{done_name}/panel")).await;
    assert_eq!(st, 200, "{hist}");
    assert_eq!(hist["timing"]["elapsed_seconds"], 3600);
    assert_eq!(cli.get("/api/orq/missing/panel").await.0, 404);
    assert_eq!(cli.req("GET", &format!("/api/orq/{done_name}/panel"), None, false).await.0, 401);
}

#[cfg(target_os = "linux")]
#[test]
fn held_advance_lock_stays_working_regardless_of_age() {
    let dir = tempfile::tempdir().unwrap();
    let tl = dir.path().join("timeline-x.jsonl");
    let lock = dir.path().join("advance.lock");
    std::fs::write(&tl, "").unwrap();
    std::fs::write(&lock, "1\n").unwrap();
    let now = runs::now();
    let old = std::time::UNIX_EPOCH + Duration::from_secs((now as u64).saturating_sub(600));
    for p in [&tl, &lock] {
        std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(old).unwrap();
    }
    let f = std::fs::OpenOptions::new().append(true).open(&lock).unwrap();
    f.lock().unwrap();
    assert_eq!(runs::activity(&tl, now).0, "working");
    drop(f);
    assert_eq!(runs::activity(&tl, now).0, "idle");
}
