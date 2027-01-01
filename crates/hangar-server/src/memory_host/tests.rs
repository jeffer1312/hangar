//! A memória sobre o `AppState` de verdade: descoberta, identidade do agente, bancada e cofre deste servidor.
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use futures_util::future::{BoxFuture, FutureExt, ready};
use serde_json::{Value, json};
use tower::ServiceExt;
use zeroize::Zeroizing;

use crate::accounts::environment::AccountEnvironment;
use crate::groups::peers::{PeerBook, PeerClient};
use crate::list::bridge::{ListBridge, ListEnv, parse_dirs};
use crate::list::facts::FactsClient;
use crate::list::mux::Mux;
use crate::list::procs::{ChildrenMap, ProcessView};
use crate::login_guests;
use crate::routes::AppState;
use crate::vault;

const NAME: &str = "tema";
const KEY: &str = "0123456789abcdef0123456789abcdef";
const SID: &str = "12345678-1234-4567-8123-123456789abc";

struct NoProcesses;

impl ProcessView for NoProcesses {
    fn children(&self, _: Duration) -> std::io::Result<Arc<ChildrenMap>> {
        Ok(Arc::default())
    }

    fn argv(&self, _: i64) -> Vec<String> {
        Vec::new()
    }
    fn cwd(&self, _: i64) -> Option<PathBuf> {
        None
    }
    fn env_var(&self, _: i64, _: &str) -> std::io::Result<Option<OsString>> {
        Ok(None)
    }
    fn start_time(&self, _: i64) -> Option<f64> {
        None
    }
    fn fds(&self, _: i64) -> Vec<PathBuf> {
        Vec::new()
    }
}

fn state(home: &Path) -> AppState {
    let mut st = AppState::new(crate::config::test_config("interno", "dono"));
    st.accounts.env = AccountEnvironment::for_home(home);
    st.hangar_dir = home.join(".hangar");
    st.origins_home = home.to_path_buf();
    st.groups = None;
    st.share = None;
    st.share_unavailable = false;
    st.peers = Arc::new(PeerClient::new(PeerBook::new(Some(
        home.join("peers.json"),
    ))));
    st.login_guests = Arc::new(login_guests::Service::new(login_guests::Settings {
        guests: home.join("guests.json"),
        vault: home.join("vault.json"),
        runtime_config: home.join("runtime-config.json"),
        sync_enabled: false,
        bootstrap: String::new(),
        secret: vec![1],
        secure: false,
        rate_max: 10.into(),
        rate_window: 300.into(),
    }));
    let program = home.join(if cfg!(windows) { "mux.cmd" } else { "mux" });
    fs::write(
        &program,
        if cfg!(windows) {
            "@exit /b 0\r\n"
        } else {
            "#!/bin/sh\nexit 0\n"
        },
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let dirs = parse_dirs(
        &json!({
            "home":home, "claude":home.join(".claude"), "codex_home":home.join(".codex"),
            "pi_sessions":home.join(".pi/agent/sessions"), "omp_config":home.join(".omp"),
            "omp_agent":home.join(".omp/agent"), "kimi_home":home.join(".kimi-code")
        })
        .to_string(),
    );
    st.list = Arc::new(ListBridge::new(
        ListEnv {
            mux: Mux::with_direct(&program, Duration::from_secs(5), home.join("psmux")),
            capture_program: program.into_os_string(),
            procs: Arc::new(NoProcesses),
            dirs,
        },
        FactsClient::new(),
    ));
    hangar_memory::settings::set(&st.hangar_dir, true).unwrap();
    st
}

/// Uma sessão sem terminal da máquina, com o sidecar que a descoberta lê.
fn headless_session(home: &Path, cwd: &Path) {
    let sidecars = home.join(".hangar/claude-headless");
    fs::create_dir_all(cwd).unwrap();
    fs::create_dir_all(&sidecars).unwrap();
    let sidecar = json!({"name":NAME, "key":KEY, "provider":"claude", "headless":true, "session_id":SID, "cwd":cwd});
    hangar_core::fs::atomic_write(&sidecars.join(format!("{NAME}.json")), sidecar.to_string().as_bytes()).unwrap();
}

/// O agente prova quem é pela chave do sidecar; o dono, pela vida da sessão descoberta.
#[tokio::test]
async fn the_real_discovery_and_agent_identity_reach_the_same_project() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless_session(home, &home.join("alpha"));
    let app = crate::memory::router(Arc::new(state(home)).memory_state());
    let send = async |request: axum::http::request::Builder, body: Value| {
        let request = request.uri("/api/memory").method("POST").body(Body::from(body.to_string())).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice::<Value>(&bytes).unwrap())
    };
    let agent = |key: &str| {
        Request::builder().header("x-hangar-key", key).header("x-hangar-session", NAME).header("x-hangar-conversation", SID)
    };
    let note = json!({"action":"save","note":{"title":"Fila","body":"Preservar a ordem de chegada."}});
    let (status, body) = send(agent(KEY), note.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["note"]["id"].as_str().expect("id da nota").to_owned();

    let (status, _) = send(agent(&"f".repeat(32)), note).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let owner = json!({"action":"search","query":"chegada","session":NAME,"lifecycle_id":format!("k:{KEY}")});
    let (status, body) = send(Request::builder(), owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["notes"][0]["id"], id);
}

/// A voz lê só as camadas sem `sessao`, e o projeto da sessão com ela.
#[tokio::test]
async fn the_owner_voice_reads_the_layers_and_the_project_of_the_named_session() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless_session(home, &home.join("alpha"));
    let st = Arc::new(state(home)).memory_state();
    let tool = async |session: &str, name: &str, raw: Value| {
        crate::memory::voice_tool(st.clone(), session, name, raw.as_object().unwrap().clone()).await
    };
    let personal = tool("", "memory_save", json!({"title": "Emojis", "body": "Sem emojis na chegada.", "layer": "pessoal"})).await.unwrap();
    assert!(personal["note"]["id"].as_str().unwrap().starts_with("pessoal:"), "{personal}");
    let refused = tool("", "memory_save", json!({"title": "Fila", "body": "Ordem de chegada."})).await.unwrap_err();
    assert!(refused.starts_with("memory_voice_needs_session"), "{refused}");
    let project = tool(NAME, "memory_save", json!({"title": "Fila", "body": "Ordem de chegada."})).await.unwrap()["note"]["id"].clone();

    let ids = |found: Value| found["notes"].as_array().unwrap().iter().map(|n| n["id"].clone()).collect::<Vec<_>>();
    let alone = ids(tool("", "memory_search", json!({"query": "chegada"})).await.unwrap());
    assert_eq!(alone, [personal["note"]["id"].clone()], "sem sessão, só as camadas");
    let with = ids(tool(NAME, "memory_search", json!({"query": "chegada"})).await.unwrap());
    assert!(with.contains(&project) && with.contains(&personal["note"]["id"]), "{with:?}");
    let missing = tool("nenhuma", "memory_search", json!({"query": "chegada"})).await.unwrap_err();
    assert!(missing.starts_with("memory_voice_needs_session"), "{missing}");
}

/// O `remember` da voz: preferência volta na chamada seguinte, fato de projeto fica no projeto, e desligada vale o arquivo.
#[tokio::test]
async fn the_voice_remembers_in_the_hangar_memory_while_it_is_on() {
    use crate::voice::assistant::{Remember, SharedMemory};
    use crate::voice::assistant_kit::{HangarMemory, kit};
    use crate::voice::memory::Kind;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless_session(home, &home.join("alpha"));
    let st = Arc::new(state(home));
    let memory = HangarMemory(st.clone());
    let own = crate::voice::machines::SelfApi::new("127.0.0.1:8765".parse().unwrap(), "dono");
    let note = |kind, text: &str, replaces: Option<String>| Remember { kind, text: text.into(), replaces, session: NAME.into() };
    assert!(!kit(&st, &own, 1).await.0.known);

    let kept = memory.remember(note(Kind::Preferencia, "Fale devagar.", None)).await.unwrap().unwrap();
    let opened = kit(&st, &own, 1).await.0;
    assert!(opened.known && opened.context.contains(&kept.id), "{}", opened.context);
    assert_eq!(opened.prefs, ["Fale devagar."]);
    let fixed = memory.remember(note(Kind::Preferencia, "Fale depressa.", Some(kept.id.clone()))).await.unwrap().unwrap();
    assert_eq!(fixed.id, kept.id);
    assert_eq!(kit(&st, &own, 1).await.0.prefs, ["Fale depressa."]);

    let project = memory.remember(note(Kind::Projeto, "O prazo é sexta.", None)).await.unwrap().unwrap();
    assert!(!project.id.contains(':'), "fato de projeto fica no projeto: {}", project.id);
    memory.forget(project.id, NAME.into()).await.unwrap().unwrap();
    // Com uma sessão de outra máquina na tela, a nota pessoal se corrige e se apaga; o fato não vai ao projeto da xará daqui.
    let away = format!("vm::{NAME}");
    let fixed = memory.remember(Remember { session: away.clone(), ..note(Kind::Preferencia, "Fale normal.", Some(kept.id.clone())) }).await.unwrap().unwrap();
    assert_eq!(fixed.id, kept.id);
    let fact = memory.remember(Remember { session: away.clone(), ..note(Kind::Projeto, "O prazo é sábado.", None) }).await.unwrap().unwrap();
    assert!(fact.id.starts_with("pessoal:"), "{}", fact.id);
    for id in [fact.id, kept.id] { memory.forget(id, away.clone()).await.unwrap().unwrap(); }
    assert!(kit(&st, &own, 1).await.0.prefs.is_empty());

    hangar_memory::settings::set(&st.hangar_dir, false).unwrap();
    assert!(memory.remember(note(Kind::Pessoa, "Médico.", None)).await.is_none());
    assert!(memory.forget("pessoal:notes/x".into(), String::new()).await.is_none());
}

/// Com o Assistente ligado aqui, a chamada abre uma rodada só de cartões com o que ele sabe, e o fim dela fecha a rodada.
#[tokio::test]
async fn the_voice_call_borrows_the_assistant_only_while_it_is_on_and_until_the_call_ends() {
    use crate::voice::assistant_kit::kit;
    let dir = tempfile::tempdir().unwrap();
    let st = Arc::new(state(dir.path()));
    let own = crate::voice::machines::SelfApi::new("127.0.0.1:8765".parse().unwrap(), "dono");
    let look = hangar_assistant_look::LookStore::new(&st.hangar_dir);
    let calm = hangar_assistant_look::Patch { rev: look.view().unwrap().rev, personality: Some(hangar_assistant_look::Personality::Calm), ..Default::default() };
    look.patch(calm, None).unwrap();
    let (off, round) = kit(&st, &own, 1).await;
    assert!(off.mcp.is_none() && round.is_none());
    assert!(off.prefs.is_empty() && !off.context.contains("Calmo:"), "sem o Assistente, a voz não tem o jeito dele: {}", off.context);
    assert!(off.context.contains("desligado"), "{}", off.context);

    let on = hangar_api::assistant::Settings { enabled: true, beta: true, instructions: "INSTRUCAO-DO-DONO".into(), ..Default::default() };
    let at = chrono::DateTime::parse_from_rfc3339("2026-10-01T12:00:00Z").unwrap().to_utc();
    crate::assistant::with_store(&st, move |store| store.save_settings(on, at)).await.unwrap();
    let (kit, round) = kit(&st, &own, 2).await;
    assert!(kit.context.contains("INSTRUCAO-DO-DONO"), "{}", kit.context);
    assert!(kit.context.find("Calmo:") > kit.context.find("INSTRUCAO-DO-DONO"), "depois das regras: {}", kit.context);
    assert!(kit.prefs.last().is_some_and(|manner| manner.contains("Calmo:") && !manner.contains('\n')), "quem fala lê só as preferências: {:?}", kit.prefs);
    let mcp = kit.mcp.unwrap();
    let token = mcp["http_headers"]["Authorization"].as_str().unwrap().strip_prefix("Bearer ").unwrap().to_owned();
    assert_ne!(token, "dono", "o token do dono não vale nesse MCP");
    assert!(st.assistant.round_for_token(token.as_bytes()).is_some_and(|round| round.cards_only()));
    drop(round);
    assert!(st.assistant.round_for_token(token.as_bytes()).is_none());
}

/// Nenhuma sessão da bancada alcança a memória do Hangar; as outras sessões alcançam.
#[test]
fn every_bench_session_is_kept_out_of_the_memory() {
    let home = tempfile::tempdir().unwrap();
    let sidecars = home.path().join(".hangar/claude-headless");
    fs::create_dir_all(&sidecars).unwrap();
    let cases = [("semmem", Some("user_no_memory"), true), ("limpa", Some("clean"), true), ("dono", Some("user"), true), ("normal", None, false)];
    for (i, (name, bench, without)) in cases.into_iter().enumerate() {
        let mut meta = json!({"name": name, "key": format!("{i:032x}"), "cwd": "/w", "session_id": "44444444-4444-4444-8444-444444444444"});
        if let Some(bench) = bench { meta["bench_env"] = json!(bench); }
        fs::write(sidecars.join(format!("{name}.json")), meta.to_string()).unwrap();
        assert_eq!(super::bench_session(home.path(), name).unwrap(), without, "{name}");
    }
    assert!(!super::bench_session(home.path(), "ausente").unwrap());
    // Sidecar ou registro ilegível não abre a porta.
    fs::write(sidecars.join("quebrado.json"), "{").unwrap();
    assert!(super::bench_session(home.path(), "quebrado").is_err());
    let key = "ab".repeat(16);
    fs::write(sidecars.join("semregistro.json"), json!({"name": "semregistro", "key": key, "cwd": "/w", "session_id": "55555555-5555-4555-8555-555555555555"}).to_string()).unwrap();
    let record = crate::session_open::record::path(home.path(), &key).unwrap();
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, "{").unwrap();
    assert!(super::bench_session(home.path(), "semregistro").is_err());
}

struct FakeKeyring;

impl vault::KeyStore for FakeKeyring {
    fn read(&self) -> BoxFuture<'_, Result<Option<vault::Key>, vault::KeyError>> {
        ready(Ok(Some(Zeroizing::new([7; 32])))).boxed()
    }

    fn write(&self, _: vault::Key) -> BoxFuture<'_, Result<(), vault::KeyError>> {
        panic!("a leitura não configura o chaveiro")
    }
}

/// Só a entrada livre sai sem pergunta, e o cofre não muda enquanto a memória a usa.
#[tokio::test]
async fn only_a_free_vault_entry_is_lent_and_the_vault_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut st = state(dir.path());
    st.vault = Arc::new(vault::Vault::new(Arc::new(FakeKeyring)));
    let entry = vault::Entry {
        id: "test".into(),
        name: "Credencial".into(),
        username: None,
        password: Zeroizing::new("segredo de teste".into()),
        url: None,
        notes: None,
        policy: vault::Policy::Free,
        raw_env: false,
        created_at: 1.0,
        updated_at: 1.0,
    };
    let doc = vault::store::Doc { entries: vec![entry], revision: 1 };
    vault::store::save(&vault::store::path(&st.hangar_dir), &[7; 32], &doc).unwrap();
    let st = Arc::new(st);
    let host = st.memory_state().host.clone();

    let lent = host.vault_entry("Credencial").await.expect("entrada livre");
    assert_eq!(lent.password.as_str(), "segredo de teste");
    let ask = vault::EntryChange { policy: Some(vault::Policy::Ask), ..Default::default() };
    let mut change = Box::pin(st.vault.update(&st.hangar_dir, "test", ask));
    assert!(change.as_mut().now_or_never().is_none());
    drop(lent);
    change.await.unwrap();
    assert!(host.vault_entry("Credencial").await.is_none());
}
