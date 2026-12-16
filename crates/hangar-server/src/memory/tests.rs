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
pub(super) const SID: &str = "12345678-1234-4567-8123-123456789abc";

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
    // Como o servidor grava: o arquivo novo trocado de nome muda a data da pasta, que a lista usa para reler.
    hangar_core::fs::atomic_write(&dir.join(format!("{NAME}.json")), sidecar.to_string().as_bytes()).unwrap();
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
        "title":"Fila", "body":"Preservar a ordem de chegada.", "kind":"decision", "pinned":true, "expected_revision":0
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

    // Edição sem expected_revision > 0 ou tentando converter para summary continua recusada.
    let invalid_edit = json!({"action":"save","note":{
        "id":id, "expected_revision":0, "title":"Fila", "body":"Sem revisão."
    }});
    post(&app, invalid_edit, Some(SID), StatusCode::FORBIDDEN).await;
    let forge_summary = json!({"action":"save","note":{
        "id":id, "expected_revision":1, "kind":"summary", "title":"Fila", "body":"Forjado."
    }});
    post(&app, forge_summary, Some(SID), StatusCode::FORBIDDEN).await;

    // Agente edita nota existente passando id + expected_revision, preservando pinned e kind omitidos.
    let edit = json!({"action":"save","note":{
        "id":id, "expected_revision":1, "title":"Fila", "body":"Preservar ordem e priorizar urgência."
    }});
    let edited = post(&app, edit, Some(SID), StatusCode::OK).await;
    assert_eq!(edited["note"]["revision"], 2);
    assert_eq!(edited["note"]["body"], "Preservar ordem e priorizar urgência.");
    assert_eq!(edited["note"]["pinned"], true);
    assert_eq!(edited["note"]["kind"], "decision");

    // Revisão obsoleta falha com conflito (409).
    let stale_edit = json!({"action":"save","note":{
        "id":id, "expected_revision":1, "title":"Fila", "body":"Revisão velha."
    }});
    post(&app, stale_edit, Some(SID), StatusCode::CONFLICT).await;

    // Histórico mantém a versão anterior no Git.
    let history = post(&app, json!({"action":"history","id":id}), Some(SID), StatusCode::OK).await;
    assert_eq!(history["notes"].as_array().unwrap().len(), 2);

    // Forget com confirm: false é rejeitado sem apagar; confirm: true exclui diretamente.
    let unconfirmed_forget = json!({"action":"forget","id":id,"expected_revision":2,"confirm":false});
    post(&app, unconfirmed_forget, Some(SID), StatusCode::BAD_REQUEST).await;
    let forget = json!({"action":"forget","id":id,"expected_revision":2,"confirm":true});
    let deleted = post(&app, forget, Some(SID), StatusCode::OK).await;
    assert_eq!(deleted["deleted"], true);
    post(&app, read, Some(SID), StatusCode::NOT_FOUND).await;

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
        provider: "claude".to_owned(),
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
async fn memory_meaning_search_is_refused_without_the_key() {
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
    config_request(
        &app,
        Some(json!({"enabled":true,"semantic":true})),
        StatusCode::CONFLICT,
    )
    .await;
    let read = post(&app, search, None, StatusCode::OK).await;
    assert_eq!(read["semantic"]["enabled"], false);
}

#[tokio::test]
async fn a_search_choice_from_a_screen_opened_before_the_memory_was_turned_off_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);
    config_request(&app, Some(json!({"enabled":false})), StatusCode::OK).await;
    for change in [
        json!({"enabled":true,"semantic":false}),
        json!({"enabled":true,"first_prompt":true}),
    ] {
        config_request(&app, Some(change), StatusCode::CONFLICT).await;
    }
    assert!(!hangar_memory::settings::read(home).unwrap().enabled);
}

#[tokio::test]
async fn memory_first_prompt_same_turn_once_and_after_stop_is_silent() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let st = Arc::new(state(tmp.path()));
    let api = super::router(st.clone());
    let before = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    post(&api,json!({"action":"save","scope_id":before["scope_id"],"note":{"title":"Fila de pagamento","body":"Confirmar o depósito."}}),None,StatusCode::OK).await;
    let signal =
        |turn: &str, query: &str| json!({"action":"recall_start","turn_id":turn,"query":query});
    let take = |turn: &str| json!({"action":"recall_take","turn_id":turn});
    let trivial = post(
        &api,
        signal("a", "Sim, obrigado"),
        Some(SID),
        StatusCode::OK,
    )
    .await;
    assert_eq!(trivial["accepted"], false);
    let start = signal("b", "Como funciona a fila de pagamento?");
    let admitted = post(&api, start.clone(), Some(SID), StatusCode::OK).await;
    assert_eq!(admitted["accepted"], true);
    st.recall.completed.notified().await;
    let wrong = post(&api, take("a"), Some(SID), StatusCode::OK).await;
    assert_eq!(wrong["context"], "");
    let current = post(&api, take("b"), Some(SID), StatusCode::OK).await;
    assert!(
        current["context"]
            .as_str()
            .unwrap()
            .contains("Confirmar o depósito.")
    );
    post(&api, start, Some(SID), StatusCode::OK).await;
    assert_eq!(
        post(&api, take("b"), Some(SID), StatusCode::OK).await["context"],
        ""
    );
    let late = post(
        &api,
        signal("c", "Fila de pagamento"),
        Some(SID),
        StatusCode::OK,
    )
    .await;
    assert_eq!(late["accepted"], false);
    assert!(hangar_memory::privacy::private_conversation(
        &st.hangar_dir,
        SID
    ));
}

#[tokio::test]
async fn memory_first_prompt_discards_cancelled_edited_and_unauthorized_results() {
    for change in ["stop", "edit", "reopen", "share", "off", "switch"] {
        let tmp = tempfile::tempdir().unwrap();
        headless(tmp.path(), "alpha");
        let st = Arc::new(state(tmp.path()));
        let api = super::router(st.clone());
        let before = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
        let save = json!({"action":"save","scope_id":before["scope_id"],"note":{"title":"Custo do comprovante","body":"Privado."}});
        let created = post(&api, save, None, StatusCode::OK).await;
        let start = json!({"action":"recall_start","turn_id":"old","query":"Corrigir custo do comprovante"});
        post(&api, start.clone(), Some(SID), StatusCode::OK).await;
        st.recall.completed.notified().await;
        assert!(super::recall::ready(&st));
        let mut expected = StatusCode::OK;
        match change {
            "stop" => {
                post(
                    &api,
                    json!({"action":"recall_stop","turn_id":"old"}),
                    Some(SID),
                    StatusCode::OK,
                )
                .await;
            }
            "edit" => {
                post(&api,json!({"action":"save","scope_id":before["scope_id"],"note":{"id":created["note"]["id"],"expected_revision":1,"title":"Correção", "body":"Mudou."}}),None,StatusCode::OK).await;
            }
            "reopen" => {
                let new = Arc::new(state(tmp.path()));
                let api = super::router(new.clone());
                post(&api, start, Some(SID), StatusCode::OK).await;
                new.recall.completed.notified().await;
                assert_eq!(
                    post(
                        &api,
                        json!({"action":"recall_take","turn_id":"old"}),
                        Some(SID),
                        StatusCode::OK
                    )
                    .await["context"],
                    ""
                );
                continue;
            }
            "share" => {
                hangar_memory::privacy::exclude_guest_session(
                    &st.hangar_dir,
                    hangar_memory::privacy::Identity::life(NAME, &format!("k:{KEY}")),
                )
                .unwrap();
                expected = StatusCode::FORBIDDEN;
            }
            "off" => {
                hangar_memory::settings::set(&st.hangar_dir, false).unwrap();
                expected = StatusCode::FORBIDDEN;
            }
            "switch" => headless(tmp.path(), "beta"),
            _ => unreachable!(),
        }
        let result = post(
            &api,
            json!({"action":"recall_take","turn_id":"old"}),
            Some(SID),
            expected,
        )
        .await;
        assert!(
            result["context"].as_str().unwrap_or_default().is_empty(),
            "{change}"
        );
        if change == "edit" {
            let second = post(
                &api,
                json!({"action":"recall_take","turn_id":"old"}),
                Some(SID),
                StatusCode::OK,
            )
            .await;
            for value in [result, second] {
                assert_eq!(value["pending"], false);
                assert_eq!(value["finished_without_match"], true);
            }
        }
        assert!(!hangar_memory::privacy::private_conversation(
            &st.hangar_dir,
            SID
        ));
    }
}

#[tokio::test]
async fn memory_first_prompt_does_not_repeat_an_opening_note() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let st = Arc::new(state(tmp.path()));
    let api = super::router(st.clone());
    let list = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    let saved=post(&api,json!({"action":"save","scope_id":list["scope_id"],"note":{"title":"Lista de encomendas","body":"Confirmar o pacote."}}),None,StatusCode::OK).await;
    let start = post(&api, json!({"action":"brief"}), Some(SID), StatusCode::OK).await;
    assert!(
        start["context"]
            .as_str()
            .unwrap()
            .contains("Confirmar o pacote.")
    );
    let first = post(
        &api,
        json!({"action":"recall_start","turn_id":"first","query":"Lista de encomendas"}),
        Some(SID),
        StatusCode::OK,
    )
    .await;
    assert_eq!(first["accepted"], true);
    st.recall.completed.notified().await;
    let taken = post(
        &api,
        json!({"action":"recall_take","turn_id":"first"}),
        Some(SID),
        StatusCode::OK,
    )
    .await;
    let text = taken["context"].as_str().unwrap();
    assert!(!text.contains("Confirmar o pacote."));
    assert!(text.contains(saved["note"]["id"].as_str().unwrap()));
}

#[tokio::test]
async fn memory_brief_layers_personal_index_and_knowledge_of_the_folder() {
    use hangar_memory::layer::{Layer, open};
    use hangar_memory::store::{Draft, Kind};
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    fs::write(tmp.path().join("alpha/Cargo.toml"), "").unwrap();
    let root = tmp.path().join(".hangar/memory");
    let draft = |id: Option<&str>, title: &str, body: &str| Draft {
        id: id.map(str::to_owned),
        title: title.into(),
        body: body.into(),
        kind: Kind::Decision,
        ..Draft::default()
    };
    open(&root, Layer::Personal).unwrap().save(draft(None, "Sem emojis", "Nunca usar emojis.")).unwrap();
    let knowledge = open(&root, Layer::Knowledge).unwrap();
    knowledge.save(draft(Some("rust/xwin"), "cargo xwin", "Compila para Windows.")).unwrap();
    knowledge.save(draft(Some("kubectl/ctx"), "Contexto", "Use --context.")).unwrap();
    let api = app(tmp.path());
    let start = post(&api, json!({"action":"brief"}), Some(SID), StatusCode::OK).await;
    let text = start["context"].as_str().unwrap();
    assert!(text.contains("[pessoal:decisions/sem-emojis] Sem emojis — Nunca usar emojis."), "{text}");
    assert!(text.contains("[conhecimento:rust/xwin] cargo xwin"), "{text}");
    assert!(!text.contains("kubectl/ctx") && text.contains("Outros temas: kubectl (1)"), "{text}");
}

#[tokio::test]
async fn memory_layer_tools_save_read_search_and_relate_across_layers() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let save = |note: Value| json!({"action":"save","note":note});
    let personal = post(&api, save(json!({"title":"Sem emojis","body":"Nunca usar emojis.","kind":"decision","layer":"pessoal"})), Some(SID), StatusCode::OK).await;
    assert_eq!(personal["note"]["id"], "pessoal:decisions/sem-emojis");
    assert_eq!(personal["note"]["layer"], "pessoal");
    assert!(tmp.path().join(".hangar/memory/private/_pessoal/decisions/sem-emojis.md").is_file());

    let knowledge = post(&api, save(json!({"title":"Emojis no terminal","body":"O terminal mostra emojis.","layer":"conhecimento","topic":"rust"})), Some(SID), StatusCode::OK).await;
    assert_eq!(knowledge["note"]["id"], "conhecimento:rust/emojis-no-terminal");

    let project = post(&api, save(json!({"title":"Emojis no changelog","body":"Tirar emojis do changelog.","kind":"decision"})), Some(SID), StatusCode::OK).await;
    let related = project["related"].as_array().unwrap();
    let rule = related.iter().find(|r| r["id"] == "pessoal:decisions/sem-emojis").expect("regra Pessoal relacionada");
    assert_eq!(rule["link"], "../../_pessoal/decisions/sem-emojis.md");
    assert!(related.iter().all(|r| r["id"] != project["note"]["id"]));
    assert_eq!(rule["layer"], "pessoal");
    let readme = post(&api, save(json!({"title":"Emojis no README","body":"Tirar emojis do README.","kind":"decision"})), Some(SID), StatusCode::OK).await;
    let sibling = readme["related"].as_array().unwrap().iter().find(|r| r["id"] == project["note"]["id"]).expect("nota do projeto relacionada");
    assert_eq!(sibling["layer"], "projeto");

    let read = post(&api, json!({"action":"read","id":"pessoal:decisions/sem-emojis"}), Some(SID), StatusCode::OK).await;
    assert_eq!(read["note"]["body"], "Nunca usar emojis.");
    let found = post(&api, json!({"action":"search","query":"emojis"}), Some(SID), StatusCode::OK).await;
    let layers: Vec<&str> = found["notes"].as_array().unwrap().iter().map(|n| n["layer"].as_str().unwrap()).collect();
    assert!(layers.contains(&"projeto") && layers.contains(&"pessoal") && layers.contains(&"conhecimento"), "{layers:?}");
    let capped = post(&api, json!({"action":"search","query":"emojis","limit":1}), Some(SID), StatusCode::OK).await;
    assert_eq!(capped["notes"].as_array().unwrap().len(), 1, "{capped}");

    let edited = post(&api, save(json!({"id":"pessoal:decisions/sem-emojis","expected_revision":1,"title":"Sem emojis","body":"Nunca usar emojis em nada."})), Some(SID), StatusCode::OK).await;
    assert_eq!(edited["note"]["revision"], 2);
    post(&api, json!({"action":"forget","id":"pessoal:decisions/sem-emojis","expected_revision":1,"confirm":true}), Some(SID), StatusCode::CONFLICT).await;
    post(&api, json!({"action":"forget","id":"pessoal:decisions/sem-emojis","expected_revision":2,"confirm":true}), Some(SID), StatusCode::OK).await;
}

#[tokio::test]
async fn memory_layer_history_marks_the_conversation_as_exposed() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let hangar = tmp.path().join(".hangar");
    hangar_memory::layer::open(&hangar.join("memory"), hangar_memory::layer::Layer::Personal)
        .unwrap()
        .save(hangar_memory::store::Draft {
            title: "Sem emojis".into(),
            body: "Nunca usar emojis.".into(),
            kind: hangar_memory::store::Kind::Decision,
            ..Default::default()
        })
        .unwrap();
    let history = post(&api, json!({"action":"history","id":"pessoal:decisions/sem-emojis"}), Some(SID), StatusCode::OK).await;
    assert_eq!(history["notes"][0]["body"], "Nunca usar emojis.");
    // O convidado não leva para uma sessão dele a conversa que viu o conteúdo privado.
    let life = format!("k:{KEY}");
    let identity = hangar_memory::privacy::Identity::life(NAME, &life);
    assert!(hangar_memory::privacy::exclude_guest_session(&hangar, identity).is_err());
}

#[tokio::test]
async fn memory_layer_tools_refuse_bad_layer_and_topic() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    for note in [
        json!({"title":"T","body":"B","layer":"equipe"}),
        json!({"title":"T","body":"B","layer":"conhecimento"}),
        json!({"title":"T","body":"B","layer":"conhecimento","topic":"inbox"}),
        json!({"title":"T","body":"B","layer":"conhecimento","topic":"linguagem/rust"}),
        json!({"title":"T","body":"B","layer":"pessoal","topic":"rust"}),
        json!({"id":"pessoal:decisions/x","expected_revision":1,"title":"T","body":"B","layer":"conhecimento"}),
    ] {
        post(&api, json!({"action":"save","note":note}), Some(SID), StatusCode::BAD_REQUEST).await;
    }
}

#[tokio::test]
async fn memory_first_prompt_finds_a_personal_note() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let st = Arc::new(state(tmp.path()));
    let api = super::router(st.clone());
    let note = json!({"title":"Lista de encomendas","body":"Confirmar o pacote no balcão.","layer":"pessoal"});
    post(&api, json!({"action":"save","note":note}), Some(SID), StatusCode::OK).await;
    let first = post(&api, json!({"action":"recall_start","turn_id":"first","query":"Lista de encomendas"}), Some(SID), StatusCode::OK).await;
    assert_eq!(first["accepted"], true);
    st.recall.completed.notified().await;
    let taken = post(&api, json!({"action":"recall_take","turn_id":"first"}), Some(SID), StatusCode::OK).await;
    let text = taken["context"].as_str().unwrap();
    assert!(text.contains("pessoal:notes/lista-de-encomendas") && text.contains("Confirmar o pacote"), "{text}");
}

pub(in crate::memory) async fn config_request(
    app: &Router,
    body: Option<Value>,
    expected: StatusCode,
) -> Value {
    let req = match body {
        Some(payload) => Request::put("/api/memory/config")
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
        None => Request::get("/api/memory/config")
            .body(Body::empty())
            .unwrap(),
    };
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, expected, "{}", parsed["code"]);
    parsed
}

#[tokio::test]
async fn memory_http_custom_storage_dir_moves_active_root() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);

    // Por componentes: o Windows separa com barra invertida e o servidor devolve o caminho canônico.
    let default_dir = |value: &Value| {
        Path::new(value.as_str().unwrap()).ends_with(".hangar/memory/private")
    };
    let initial = config_request(&app, None, StatusCode::OK).await;
    assert_eq!(initial["storage_dir"], Value::Null);
    assert!(default_dir(&initial["effective_storage_dir"]));
    config_request(&app, Some(json!({"enabled": true})), StatusCode::OK).await;

    // Caminho relativo é recusado sem perder a configuração anterior.
    config_request(
        &app,
        Some(json!({"enabled": true, "storage_dir": "relativa/memorias"})),
        StatusCode::BAD_REQUEST,
    )
    .await;

    // Caminho com ~/ expande para o HOME da conta e redireciona notas novas.
    let updated = config_request(
        &app,
        Some(json!({"enabled": true, "storage_dir": "~/minhas-memorias"})),
        StatusCode::OK,
    )
    .await;
    let custom_root = home.join("minhas-memorias").canonicalize().unwrap();
    assert_eq!(
        Path::new(updated["effective_storage_dir"].as_str().unwrap()),
        custom_root.as_path()
    );

    let listed = post(&app, json!({"action": "search"}), None, StatusCode::OK).await;
    let scope_id = listed["scope_id"].as_str().unwrap();
    assert!(Path::new(listed["storage_path"].as_str().unwrap()).starts_with(&custom_root));
    post(
        &app,
        json!({
            "action": "save",
            "scope_id": scope_id,
            "note": {"title": "Pasta própria", "body": "Salva fora de ~/.hangar."}
        }),
        None,
        StatusCode::OK,
    )
    .await;
    assert!(custom_root.join("alpha").join("index.md").is_file());

    // String vazia restaura o caminho padrão.
    let restored = config_request(
        &app,
        Some(json!({"enabled": true, "storage_dir": ""})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(restored["storage_dir"], Value::Null);
    assert!(default_dir(&restored["effective_storage_dir"]));
}

#[tokio::test]
async fn memory_http_claude_import_lists_previews_imports_and_undoes() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);

    let alpha_cwd = home.join("alpha").canonicalize().unwrap();
    let encoded_alpha: String = alpha_cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let claude_alpha = home
        .join(".claude/projects")
        .join(&encoded_alpha)
        .join("memory");
    fs::create_dir_all(&claude_alpha).unwrap();
    fs::write(
        claude_alpha.join("MEMORY.md"),
        "# Índice\n- [regra](regra.md)\n",
    )
    .unwrap();
    fs::write(
        claude_alpha.join("regra.md"),
        "---\nname: Regra do deploy\ndescription: Sempre validar migrações antes.\ntype: feedback\n---\n\nRodar o check de schema antes do rollout.\n",
    )
    .unwrap();

    let initial = post(&app, json!({"action": "search"}), None, StatusCode::OK).await;
    let scope_id = initial["scope_id"].as_str().unwrap();

    let sources = post(
        &app,
        json!({"action": "claude_sources", "scope_id": scope_id}),
        None,
        StatusCode::OK,
    )
    .await;
    let list = sources["sources"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["folder"], encoded_alpha);
    assert_eq!(list[0]["note_count"], 1);
    assert_eq!(list[0]["matches_current"], true);

    let preview = post(
        &app,
        json!({
            "action": "preview",
            "scope_id": scope_id,
            "claude_project": encoded_alpha
        }),
        None,
        StatusCode::OK,
    )
    .await;
    let digest = preview["digest"].as_str().unwrap();
    let entry_id = preview["entries"][0]["id"].as_str().unwrap();
    assert_eq!(preview["entries"][0]["title"], "Regra do deploy");

    let imported = post(
        &app,
        json!({
            "action": "import",
            "scope_id": scope_id,
            "claude_project": encoded_alpha,
            "digest": digest,
            "selected": [entry_id]
        }),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(imported["imported"], 1);
    let batch = imported["batch"].as_str().unwrap();

    let found = post(
        &app,
        json!({"action": "search", "scope_id": scope_id, "query": "rollout schema"}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(found["notes"][0]["title"], "Regra do deploy");

    let undone = post(
        &app,
        json!({"action": "undo_import", "scope_id": scope_id, "batch": batch}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(undone["undone"], true);

    let after = post(
        &app,
        json!({"action": "search", "scope_id": scope_id}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(after["notes"], json!([]));
}

#[tokio::test]
async fn memory_http_summary_exposes_dream_and_openrouter_apis_and_model_selection() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let st = state(home);

    // Configura chave Anthropic do Sonho em dream/config.json.
    let dream_dir = st.hangar_dir.join("dream");
    fs::create_dir_all(&dream_dir).unwrap();
    fs::write(
        dream_dir.join("config.json"),
        json!({"enabled": true, "api_key": "chave-sintetica-teste"}).to_string(),
    )
    .unwrap();

    // `state` já liga a Memória; sem o arquivo de configuração, esta é a primeira ativação, que
    // sai do Manual sozinha quando já há API pronta.
    fs::remove_file(st.hangar_dir.join("memory/settings.json")).unwrap();
    let app = super::router(Arc::new(st));

    let enabled = config_request(&app, Some(json!({"enabled": true})), StatusCode::OK).await;
    assert_eq!(enabled["dream_api_available"], true);
    assert_eq!(enabled["summary"], "dream_api");
    assert_eq!(enabled["effective_summary_model"], "claude-haiku-5-5");
    assert!(enabled["summary_models"]["dream_api"].is_array());

    // Trocar explicitamente para Sonnet 5.5 + fallback local para Claude Haiku (conta de maior folga).
    let sonnet = config_request(
        &app,
        Some(json!({
            "enabled": true,
            "summary": "dream_api",
            "summary_model": "claude-sonnet-5-5",
            "summary_fallback": {"provider": "claude", "model": "haiku"}
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(sonnet["summary_model"], "claude-sonnet-5-5");
    assert_eq!(sonnet["effective_summary_model"], "claude-sonnet-5-5");
    assert_eq!(sonnet["summary_fallback"]["provider"], "claude");
    assert_eq!(sonnet["effective_summary_fallback_model"], "haiku");

    // Escolher harness local diretamente (sem atrelar a uma única conta).
    let harness = config_request(
        &app,
        Some(json!({
            "enabled": true,
            "summary": {"harness": {"provider": "claude"}},
            "summary_model": "haiku"
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(harness["summary"], json!({"harness": {"provider": "claude"}}));
    assert_eq!(harness["effective_summary_model"], "haiku");

    // Limpar fallback com provider vazio.
    let cleared = config_request(
        &app,
        Some(json!({
            "enabled": true,
            "summary_fallback": {"provider": ""}
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(cleared["summary_fallback"], Value::Null);

    // Escolher OpenRouter sem chave configurada é recusado com 409.
    config_request(
        &app,
        Some(json!({"enabled": true, "summary": "openrouter"})),
        StatusCode::CONFLICT,
    )
    .await;

    // Escolher Manual explicitamente continua permitido.
    let manual = config_request(
        &app,
        Some(json!({"enabled": true, "summary": "manual"})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(manual["summary"], "manual");
    assert_eq!(manual["effective_summary_model"], Value::Null);
}

#[tokio::test]
async fn memory_http_claude_global_sources_and_import_routes_by_project() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let app = app(home);

    let repo_a = home.join("projetos/repo-a");
    let repo_b = home.join("projetos/repo-b");
    fs::create_dir_all(&repo_a).unwrap();
    fs::create_dir_all(&repo_b).unwrap();
    let canon_a = repo_a.canonicalize().unwrap();
    let canon_b = repo_b.canonicalize().unwrap();
    let encode = |p: &Path| -> String {
        p.to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect()
    };
    let enc_a = encode(&canon_a);
    let enc_b = encode(&canon_b);
    let mem_a = home.join(".claude/projects").join(&enc_a).join("memory");
    let mem_b = home.join(".claude-extra/projects").join(&enc_b).join("memory");
    fs::create_dir_all(&mem_a).unwrap();
    fs::create_dir_all(&mem_b).unwrap();
    // O `cwd` da sessão dispensa reconstruir o caminho pelo nome da pasta, que no Windows
    // começa por `\\?\C:\` depois do `canonicalize`.
    for (mem, cwd) in [(&mem_a, &canon_a), (&mem_b, &canon_b)] {
        fs::write(
            mem.parent().unwrap().join("sessao.jsonl"),
            format!("{}\n", json!({ "cwd": cwd })),
        )
        .unwrap();
    }
    fs::write(
        mem_a.join("feedback_a.md"),
        "---\nname: Regra A\ntype: feedback\n---\nRegra do projeto A.\n",
    )
    .unwrap();
    fs::write(
        mem_b.join("fix_b.md"),
        "# Solução B\n\nCorreção do projeto B.\n",
    )
    .unwrap();

    // GET /api/memory/claude/sources lista os dois projetos descobertos nas duas contas.
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/memory/claude/sources")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 128 * 1024).await.unwrap()).unwrap();
    let groups = body["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);

    // POST /api/memory/claude/import importa todos para as respectivas pastas legíveis.
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/memory/claude/import")
                .header("content-type", "application/json")
                .body(Body::from(json!({"all": true}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let report: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 128 * 1024).await.unwrap()).unwrap();
    assert_eq!(report["imported_notes"], 2);
    assert_eq!(report["projects"].as_array().unwrap().len(), 2);

    let private = home.join(".hangar/memory/private");
    assert!(private.join("repo-a/decisions/regra-a.md").is_file());
    assert!(private.join("repo-b/solutions/solucao-b.md").is_file());
    assert!(private.join("index.md").is_file());
}

/// A bancada sem memória (e a limpa) não alcança a memória do Hangar nem pelas tools; as outras sessões alcançam.
#[test]
fn a_bench_session_without_memory_is_kept_out_of_the_memory() {
    let home = tempfile::tempdir().unwrap();
    let sidecars = home.path().join(".hangar/claude-headless");
    fs::create_dir_all(&sidecars).unwrap();
    let cases = [("semmem", Some("user_no_memory"), true), ("limpa", Some("clean"), true), ("dono", Some("user"), false), ("normal", None, false)];
    for (i, (name, bench, without)) in cases.into_iter().enumerate() {
        let mut meta = json!({"name": name, "key": format!("{i:032x}"), "cwd": "/w", "session_id": "44444444-4444-4444-8444-444444444444"});
        if let Some(bench) = bench { meta["bench_env"] = json!(bench); }
        fs::write(sidecars.join(format!("{name}.json")), meta.to_string()).unwrap();
        assert_eq!(super::bench_without_memory(home.path(), name), without, "{name}");
    }
    assert!(!super::bench_without_memory(home.path(), "ausente"));
}

#[test]
fn memory_opening_is_remembered_for_claude_and_codex_only() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(tmp.path());
    let scope = |provider: &str| super::Scope {
        provider: provider.to_owned(),
        key: Some(KEY.into()),
        name: NAME.into(),
        life: "t:123".into(),
        public_life: "t:123".into(),
        sid: Some(format!("{SID}-{provider}")),
        project: "test".into(),
        cwd: PathBuf::new(),
        generation: 1,
        claude_terminal: false,
        transfer: None,
        transcript: None,
    };
    for provider in ["claude", "codex", "pi"] {
        super::recall::record_opening(&st, &scope(provider), vec![("decisions/x".into(), 1)]).unwrap();
    }
    assert_eq!(super::recall::openings(&st), 2);
}

async fn layer_post(app: &Router, payload: Value, agent: bool, expected: StatusCode) -> Value {
    let mut request = Request::post("/api/memory/layer").header("content-type", "application/json");
    if agent {
        request = request.header("x-hangar-key", KEY).header("x-hangar-session", NAME);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, expected, "{body}");
    body
}

#[tokio::test]
async fn memory_layer_route_imports_into_a_topic_undoes_and_refuses_agents() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let md = "# cargo xwin\n\nCompila para Windows.";
    let base = json!({"layer":"conhecimento","topic":"rust","markdown":md});
    let with = |extra: Value| {
        let mut body = base.clone();
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };
    let preview = layer_post(&api, with(json!({"action":"preview"})), false, StatusCode::OK).await;
    assert_eq!(preview["entries"][0]["id"], "rust/cargo-xwin");
    let import = with(json!({"action":"import","digest":preview["digest"],"selected":["rust/cargo-xwin"]}));
    let imported = layer_post(&api, import.clone(), false, StatusCode::OK).await;
    assert_eq!(imported["imported"], 1);
    let file = tmp.path().join(".hangar/memory/private/_conhecimento/rust/cargo-xwin.md");
    assert!(file.is_file());
    let again = layer_post(&api, import, false, StatusCode::OK).await;
    assert_eq!(again["imported"], 0);

    let undo = json!({"action":"undo","layer":"conhecimento","batch":imported["batch"]});
    assert_eq!(layer_post(&api, undo, false, StatusCode::OK).await["undone"], true);
    assert!(!file.exists());

    for refused in [
        json!({"action":"preview","layer":"conhecimento","markdown":md}),
        json!({"action":"preview","layer":"projeto","markdown":md}),
        json!({"action":"preview","layer":"pessoal","topic":"rust","markdown":md}),
    ] {
        layer_post(&api, refused, false, StatusCode::BAD_REQUEST).await;
    }
    let agent = json!({"action":"preview","layer":"pessoal","markdown":md});
    layer_post(&api, agent, true, StatusCode::FORBIDDEN).await;
}
