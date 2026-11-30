//! Convidado com login usando o Hangar preso à pasta dele: pastas, leituras e rotas da sessão.
use hangar_server::{accounts::{AccountService, environment::AccountEnvironment}, list::{bridge::{ListBridge, ListEnv, parse_dirs}, facts::FactsClient, mux::Mux}, login_guests::{Service, Settings}, routes::AppState};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// Duas sessões do dono no multiplexador falso: `s0` em `w0` e `s1` em `w1`. A convidada "ana" tem a
/// pasta `root` (relativa à base) e é dona das sessões `claimed`.
struct Rig { _dir: tempfile::TempDir, base: PathBuf, address: std::net::SocketAddr, task: tokio::task::JoinHandle<()>, client: reqwest::Client }

impl Drop for Rig { fn drop(&mut self) { self.task.abort(); } }

impl Rig {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self.client.request(method, format!("http://{}{path}", self.address)).bearer_auth("guest-token");
        if let Some(body) = body { request = request.json(&body); }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let bytes = response.bytes().await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())))
    }
    async fn get(&self, path: &str) -> (u16, Value) { self.call(reqwest::Method::GET, path, None).await }
    async fn post(&self, path: &str, body: Value) -> (u16, Value) { self.call(reqwest::Method::POST, path, Some(body)).await }
}

async fn rig(root: &str, sees_owner: bool, claimed: &[&str]) -> Rig {
    let dir = crate::physical_tempdir();
    let base = dir.path().to_owned();
    let program = crate::list_support::sessions(&base, 2);
    let home = base.join("home");
    let claude = home.join(".claude");
    std::fs::create_dir_all(home.join(".hangar")).unwrap();
    let mut state = AppState::new(crate::fake::config(""));
    state.accounts = AccountService::new(AccountEnvironment::from_map([("HOME".into(), home.to_string_lossy().into_owned()),
        ("USERPROFILE".into(), home.to_string_lossy().into_owned())].into()));
    state.list = Arc::new(ListBridge::new(ListEnv { mux: Mux::with_program(&program, Duration::from_secs(5)), capture_program: program.into_os_string(),
        procs: Arc::new(hangar_server::list::procs::SystemProcs::default()),
        dirs: parse_dirs(&json!({"home": home, "claude": claude, "codex_home": home.join(".codex"), "pi_sessions": home.join(".pi/agent/sessions"),
            "omp_config": home.join(".omp"), "omp_agent": home.join(".omp/agent"), "kimi_home": home.join(".kimi-code")}).to_string()) }, FactsClient::new()));
    let service = Service::new(Settings { guests: claude.join("guests.json"), vault: home.join("vault.json"), runtime_config: claude.join("runtime-config.json"),
        sync_enabled: false, bootstrap: String::new(), secret: vec![1], secure: false, rate_max: 10.into(), rate_window: 300.into() });
    service.store.create("Ana", base.join(root).to_str().unwrap(), sees_owner, true, "ana".into(), "guest-token".into()).unwrap();
    for name in claimed { service.store.claim(name, "ana", None).unwrap(); }
    state.share = None;
    state.login_guests = Arc::new(service);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, hangar_server::routes::router(Arc::new(state))
        .into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap() });
    Rig { _dir: dir, base, address, task, client: reqwest::Client::new() }
}

/// Criar pasta e ler o Git de uma pasta valem para a convidada só dentro da pasta dela.
#[tokio::test]
async fn folder_routes_reach_the_handler_and_stay_inside_the_root() {
    let rig = rig("w0", false, &[]).await;
    let root = rig.base.join("w0");
    let (status, body) = rig.post("/api/fs/mkdir", json!({"root": root, "name": "novo"})).await;
    assert_eq!(status, 200, "{body}");
    assert!(root.join("novo").is_dir());
    let outside = rig.base.join("w1");
    let (status, body) = rig.post("/api/fs/mkdir", json!({"root": outside, "name": "fora"})).await;
    assert!((400..500).contains(&status) && body["detail"]["code"] != "erro_fora_do_convidado", "{status} {body}");
    assert!(!outside.join("fora").exists());
    let (status, body) = rig.get(&format!("/api/fs/git?root={}", root.display())).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = rig.get(&format!("/api/fs/git?root={}", outside.display())).await;
    assert!((400..500).contains(&status) && body["detail"]["code"] != "erro_fora_do_convidado", "{status} {body}");
    for tail in ["fetch", "pull", "switch", "branch"] {
        let (status, body) = rig.post(&format!("/api/fs/git/{tail}"), json!({"root": outside, "branch": "x", "name": "x"})).await;
        assert!((400..500).contains(&status) && body["detail"]["code"] != "erro_fora_do_convidado", "{tail}: {status} {body}");
    }
}

/// Passou do porteiro e do handler: qualquer resposta menos a recusa de quem não é o dono.
fn reached((status, body): &(u16, Value), what: &str) { assert!(*status != 403 && *status != 401, "{what}: {status} {body}"); }
fn refused((status, body): &(u16, Value), what: &str) { assert_eq!(*status, 403, "{what}: {body}"); }

/// Os padrões de abertura do servidor a convidada lê para abrir sessão igual; gravar continua do dono.
#[tokio::test]
async fn session_defaults_are_read_only_for_the_guest() {
    let rig = rig("w0", false, &[]).await;
    let (status, body) = rig.get("/api/session-defaults?provider=claude").await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = rig.get("/api/session-options").await;
    assert_eq!(status, 200, "{body}");
    refused(&rig.call(reqwest::Method::PUT, "/api/session-defaults?provider=claude", Some(json!({"defaults": null}))).await, "PUT session-defaults");
    refused(&rig.call(reqwest::Method::PUT, "/api/session-options", Some(json!({"options": {}}))).await, "PUT session-options");
}

/// Novidades, manual, avisos da atualização, Mermaid, vozes e a escolha de envio do Jev são leitura de uso.
#[tokio::test]
async fn reading_routes_reach_the_guest() {
    let rig = rig("w0", false, &[]).await;
    for path in ["/api/news", "/api/manual", "/api/update/notes", "/api/tts/voices", "/api/jev/delivery"] {
        reached(&rig.get(path).await, path);
    }
    let (status, body) = rig.get("/api/update/arrived?device=guest-phone").await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = rig.post("/api/update/arrived/seen", json!({"device": "guest-phone", "through": 0})).await;
    assert_eq!(status, 200, "{body}");
    reached(&rig.post("/api/mermaid", json!({"source": "graph TD; A-->B"})).await, "mermaid");
}

/// Planos, subagentes, artefatos e páginas da sessão que a convidada vê; a do dono que ela não vê continua fechada.
#[tokio::test]
async fn session_panels_reach_the_guest_who_sees_the_session() {
    let rig = rig("w0", false, &["s0"]).await;
    for tail in ["subagents", "subagents/agente", "artifacts", "plan", "plans", "plan-preview?path=x.md", "pages/p1", "pages/p1/shot"] {
        reached(&rig.get(&format!("/api/sessions/s0/{tail}")).await, tail);
        refused(&rig.get(&format!("/api/sessions/s1/{tail}")).await, tail);
    }
    for tail in ["plan-pin", "plan-step", "plan-archive"] {
        reached(&rig.post(&format!("/api/sessions/s0/{tail}"), json!({})).await, tail);
    }
}

/// Reabrir, dispensar, trocar de modo e retomar: só na sessão dela, nunca na do dono que ela enxerga.
#[tokio::test]
async fn lifecycle_routes_reach_only_the_guest_own_sessions() {
    let rig = rig("w0", true, &["s0"]).await;
    for (tail, body) in [("reopen", json!({})), ("dismiss", json!({})), ("modo-execucao", json!({"terminal": false})), ("resume", json!({}))] {
        reached(&rig.post(&format!("/api/sessions/s0/{tail}"), body.clone()).await, tail);
        refused(&rig.post(&format!("/api/sessions/s1/{tail}"), body).await, tail);
    }
}

/// Comandos, atalhos e terminais de atalho rodam na pasta da sessão: a do dono fora da pasta dela fica fechada.
#[tokio::test]
async fn folder_bound_session_routes_stay_inside_the_root() {
    let rig = rig("w0", true, &["s0"]).await;
    for tail in ["runners", "run/pane", "shortcut-terminals", "project-shortcuts"] {
        reached(&rig.get(&format!("/api/sessions/s0/{tail}")).await, tail);
        let outside = rig.get(&format!("/api/sessions/s1/{tail}")).await;
        refused(&outside, tail);
        assert_eq!(outside.1["detail"]["code"], "erro_fora_da_pasta", "{tail}");
    }
}

/// O Git da pasta conta as sessões que a troca de branch afeta, mas só as que a convidada vê.
#[tokio::test]
async fn folder_git_lists_only_the_sessions_the_guest_sees() {
    let rig = rig("", false, &["s0"]).await;
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&rig.base).output().unwrap().status.success());
    git(&["init", "-q"]);
    let (status, body) = rig.get(&format!("/api/fs/git?root={}", rig.base.display())).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["sessions"], json!(["s0"]), "{body}");
}

/// Contas e cotas do dono não valem para a convidada: o porteiro recusa, sem prometer a rota.
#[tokio::test]
async fn owner_accounts_are_refused_at_the_gate() {
    let rig = rig("w0", false, &[]).await;
    for path in ["/api/claude-configs", "/api/codex-contas", "/api/cotas"] {
        let answer = rig.get(path).await;
        refused(&answer, path);
        assert_eq!(answer.1["detail"]["code"], "erro_fora_do_convidado", "{path}: {}", answer.1);
    }
}

/// Trocar de modo e retomar conferem a pasta da sessão dela, como o reabrir: fora do root, não.
#[tokio::test]
async fn own_session_outside_the_root_does_not_switch_mode_or_resume() {
    let rig = rig("w0", false, &["s0", "s1"]).await;
    for (tail, body) in [("modo-execucao", json!({"terminal": false})), ("resume", json!({}))] {
        let answer = rig.post(&format!("/api/sessions/s1/{tail}"), body).await;
        refused(&answer, tail);
        assert_eq!(answer.1["detail"]["code"], "erro_fora_da_pasta", "{tail}");
    }
}

/// O aparelho do convidado é guardado à parte: ele não marca visto no aparelho do dono nem tira um
/// aparelho do dono do teto de 50.
#[tokio::test]
async fn guest_does_not_mark_seen_on_the_owner_device_nor_evict_it() {
    let rig = rig("w0", false, &[]).await;
    let file = rig.base.join("home/.hangar/update-news.json");
    let old = "2026-01-01T00:00:00Z";
    let mut devices = serde_json::Map::new();
    devices.insert("phone".into(), json!({"cursor": 0, "at": old}));
    for i in 1..50 { devices.insert(format!("owner-{i}"), json!({"cursor": 0, "at": old})); }
    std::fs::write(&file, json!({"seq": 1, "arrivals": [{"seq": 1, "from": "a", "to": "b", "at": old,
        "news": [{"id": "n1", "kind": "new"}]}], "devices": devices}).to_string()).unwrap();
    let (status, body) = rig.get("/api/update/arrived?device=phone").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["news"], json!([]), "o aparelho do convidado nasce agora, não herda o cursor do dono: {body}");
    let (status, body) = rig.post("/api/update/arrived/seen", json!({"device": "phone", "through": 1})).await;
    assert_eq!(status, 200, "{body}");
    for i in 0..3 { assert_eq!(rig.get(&format!("/api/update/arrived?device=guest-{i}")).await.0, 200); }
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["devices"]["phone"]["cursor"], 0, "visto do convidado não mexe no aparelho do dono");
    let owner = saved["devices"].as_object().unwrap().keys().filter(|id| *id == "phone" || id.starts_with("owner-")).count();
    assert_eq!(owner, 50, "nenhum aparelho do dono despejado");
}

/// Pasta da convidada dentro de um repositório acima dela: o Git da pasta não mostra o do dono.
#[tokio::test]
async fn folder_git_of_a_repo_above_the_root_is_not_a_repo_for_the_guest() {
    let rig = rig("w0", false, &[]).await;
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&rig.base).output().unwrap().status.success());
    let (status, body) = rig.get(&format!("/api/fs/git?root={}", rig.base.join("w0").display())).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"repo": false}), "{body}");
}

/// Trocar de branch conta também as sessões que a convidada não vê, sem dizer nome nem pasta delas.
#[tokio::test]
async fn branch_switch_counts_hidden_sessions_without_naming_them() {
    let rig = rig("", false, &[]).await;
    let git = |args: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args)
        .current_dir(&rig.base).output().unwrap().status.success(), "{args:?}");
    git(&["init", "-q"]);
    std::fs::write(rig.base.join(".gitignore"), "*\n").unwrap();
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&["branch", "outra"]);
    let (status, body) = rig.post("/api/fs/git/switch", json!({"root": rig.base, "branch": "outra"})).await;
    assert!((400..500).contains(&status), "{status} {body}");
    assert_eq!(body["detail"]["code"], "erro_git_folder_sessions", "{body}");
    let text = body.to_string();
    for hidden in ["s0", "s1", "w0", "w1"] { assert!(!text.contains(hidden), "{hidden} vazou: {text}"); }
    let (_, body) = rig.get(&format!("/api/fs/git?root={}", rig.base.display())).await;
    assert_eq!((body["sessions"].clone(), body["other_sessions"].clone()), (json!([]), json!(2)), "{body}");
}
