//! Percorre a autorização HTTP, a descoberta da vida e o armazenamento local sem abrir porta.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::accounts::environment::AccountEnvironment;
use crate::groups::peers::{PeerBook, PeerClient};
use crate::list::bridge::{ListBridge, ListEnv, parse_dirs};
use crate::list::facts::FactsClient;
use crate::list::mux::Mux;
use crate::list::procs::{ChildrenMap, ProcessView};
use crate::login_guests;
use crate::routes::AppState;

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

pub(super) fn headless(home: &Path, project: &str) {
    let cwd = home.join(project);
    let dir = home.join(".hangar/claude-headless");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let sidecar = json!({
        "name":NAME, "key":KEY, "provider":"claude", "headless":true,
        "session_id":SID, "cwd":cwd
    });
    fs::write(dir.join(format!("{NAME}.json")), sidecar.to_string()).unwrap();
}

fn app(home: &Path) -> Router {
    super::router(Arc::new(state(home)))
}

pub(super) fn state(home: &Path) -> AppState {
    let mut st = AppState::new(crate::config::Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        internal_secret: "interno".into(),
        auth_token: "dono".into(),
        log_path: None,
        trusted: crate::auth::TrustedHosts::parse("127.0.0.1"),
    });
    let path = home.to_str().unwrap();
    st.accounts.env = AccountEnvironment::from_pairs([("HOME", path), ("USERPROFILE", path)]);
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

pub(super) async fn post(
    app: &Router,
    mut payload: Value,
    agent_sid: Option<&str>,
    expected: StatusCode,
) -> Value {
    let mut request = Request::post("/api/memory").header("content-type", "application/json");
    if let Some(sid) = agent_sid {
        request = request
            .header("x-hangar-key", KEY)
            .header("x-hangar-session", NAME)
            .header("x-hangar-conversation", sid);
    } else {
        payload["session"] = json!(NAME);
        payload["lifecycle_id"] = json!(format!("k:{KEY}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, expected, "{}", body["code"]);
    body
}

#[tokio::test]
async fn memory_http_owner_scope_and_agent_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);
    let initial = post(&app, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_eq!(initial["notes"], json!([]));
    let scope_id = initial["scope_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .expect("escopo inicial");

    let save = json!({"action":"save","scope_id":scope_id,"note":{
        "title":"Fila", "body":"Preservar a ordem de chegada.", "expected_revision":0
    }});
    let created = post(&app, save, None, StatusCode::OK).await;
    assert_eq!(created["scope_id"], scope_id);
    let id = created["note"]["id"].as_str().expect("ID da nota");
    assert_eq!(created["note"]["revision"], 1);
    let search = json!({"action":"search","query":"chegada","scope_id":scope_id});
    let found = post(&app, search.clone(), None, StatusCode::OK).await;
    assert_eq!(found["notes"][0]["id"], id);

    let read = json!({"action":"read","id":id});
    post(
        &app,
        read.clone(),
        Some("outra-conversa"),
        StatusCode::FORBIDDEN,
    )
    .await;
    let note = post(&app, read.clone(), Some(SID), StatusCode::OK).await;
    assert_eq!(note["note"]["body"], "Preservar a ordem de chegada.");
    let edit = json!({"action":"save","note":{
        "id":id, "expected_revision":1, "title":"Fila", "body":"Inverter a ordem."
    }});
    post(&app, edit, Some(SID), StatusCode::FORBIDDEN).await;
    let forget = json!({"action":"forget","id":id,"expected_revision":1,"confirm":true});
    let pending = post(&app, forget, Some(SID), StatusCode::OK).await;
    assert_eq!(pending["deleted"], false);
    assert_eq!(pending["confirmation_required"], true);
    let preserved = post(&app, read, Some(SID), StatusCode::OK).await;
    assert_eq!(preserved["note"]["revision"], 1);
    assert_eq!(preserved["note"]["body"], "Preservar a ordem de chegada.");

    // A vida continua a mesma, mas a sessão passou a trabalhar em outro projeto.
    headless(home, "beta");
    let stale = post(&app, search, None, StatusCode::CONFLICT).await;
    assert_eq!(stale["code"], "memory_scope_changed");
    let new_scope = post(&app, json!({"action":"search"}), None, StatusCode::OK).await;
    assert_ne!(new_scope["scope_id"], scope_id);
    assert_eq!(new_scope["notes"], json!([]));
}

#[test]
fn memory_life_accepts_only_the_claude_pane_key_and_birth() {
    let scope = super::Scope {
        key: Some(KEY.into()),
        name: NAME.into(),
        life: "t:123".into(),
        public_life: "t:123".into(),
        sid: Some(SID.into()),
        project: "test".into(),
        cwd: PathBuf::new(),
        generation: 1,
        claude_terminal: true,
        transfer: None,
        transcript: None,
    };
    assert!(scope.owner_life("t:123"));
    assert!(scope.owner_life(&format!("k:{KEY}")));
    assert!(!scope.owner_life("k:outra"));
    assert!(!scope.owner_life("t:456"));
}

#[tokio::test]
async fn memory_http_unbind_recovers_after_a_folder_becomes_a_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    headless(home, "source");
    let target = home.join("target");
    fs::create_dir(&target).unwrap();
    let app = app(home);
    let search = json!({"action":"search"});
    let original = post(&app, search.clone(), None, StatusCode::OK).await;
    let link = json!({"action":"bind","scope_id":original["scope_id"],"target":target});
    let bound = post(&app, link, None, StatusCode::OK).await;
    assert_ne!(bound["scope_id"], original["scope_id"]);

    let git = home.join("source/.git");
    fs::create_dir_all(git.join("refs/heads")).unwrap();
    fs::create_dir(git.join("objects")).unwrap();
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    post(&app, search.clone(), None, StatusCode::CONFLICT).await;
    let stale = json!({"action":"unbind","scope_id":original["scope_id"]});
    post(&app, stale, None, StatusCode::CONFLICT).await;
    let correct = json!({"action":"unbind","scope_id":bound["scope_id"]});
    let unbound = post(&app, correct, None, StatusCode::OK).await;
    assert_eq!(unbound["bound"], false);
    assert_eq!(
        post(&app, search, None, StatusCode::OK).await["scope_id"],
        original["scope_id"]
    );
}

#[tokio::test]
async fn memory_embedding_only_the_owner_can_consent_to_a_specific_project() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);
    let search = json!({"action":"search"});
    let initial = post(&app, search.clone(), None, StatusCode::OK).await;
    assert_eq!(initial["search_mode"], "text");
    let status = &initial["semantic"];
    assert_eq!(status["state"], "off");
    assert_eq!(status["available"], false);
    assert_eq!(status["enabled"], false);
    let mut change = json!({"action":"semantic","enabled":true,"consent_id":status["consent_id"]});
    post(&app, change.clone(), Some(SID), StatusCode::FORBIDDEN).await;
    change["scope_id"] = initial["scope_id"].clone();
    post(&app, change.clone(), None, StatusCode::BAD_REQUEST).await;
    let read = post(&app, search, None, StatusCode::OK).await;
    assert_eq!(read["semantic"]["enabled"], false);
}
