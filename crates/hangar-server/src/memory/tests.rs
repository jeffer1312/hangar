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

use super::{OPENING_WAIT, wait_for};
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
    headless_in(home, project, SID);
}

fn headless_in(home: &Path, project: &str, sid: &str) {
    let cwd = home.join(project);
    let dir = home.join(".hangar/claude-headless");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let sidecar = json!({
        "name":NAME, "key":KEY, "provider":"claude", "headless":true,
        "session_id":sid, "cwd":cwd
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

#[tokio::test(start_paused = true)]
async fn memory_opening_after_clear_waits_for_the_new_conversation() {
    // O hook do /clear pede com o ID novo antes de o servidor gravar a troca.
    let mut reads = 0;
    let waited = wait_for(OPENING_WAIT, || {
        reads += 1;
        let arrived = reads == 4;
        async move { Ok(arrived) }
    });
    waited.await.unwrap();
    assert_eq!(reads, 4);
    // A troca que nunca chega solta o pedido no prazo, para a conferência de sempre recusar.
    let start = tokio::time::Instant::now();
    wait_for(OPENING_WAIT, || async { Ok(false) }).await.unwrap();
    assert_eq!(start.elapsed(), OPENING_WAIT);
    // A conferência presa também conta no prazo.
    let start = tokio::time::Instant::now();
    wait_for(OPENING_WAIT, std::future::pending).await.unwrap();
    assert_eq!(start.elapsed(), OPENING_WAIT);
}

#[tokio::test]
async fn memory_opening_is_given_only_to_the_conversation_of_the_session() {
    const NEXT: &str = "87654321-1234-4567-8123-123456789abc";
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let list = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    post(&api, json!({"action":"save","scope_id":list["scope_id"],"note":{"title":"Encomendas","body":"Confirmar o pacote."}}), None, StatusCode::OK).await;
    post(&api, json!({"action":"brief"}), Some(NEXT), StatusCode::FORBIDDEN).await;
    headless_in(tmp.path(), "alpha", NEXT);
    let start = post(&api, json!({"action":"brief"}), Some(NEXT), StatusCode::OK).await;
    assert!(start["context"].as_str().unwrap().contains("Confirmar o pacote."));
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
async fn memory_save_and_read_name_the_project_only_in_the_project_layer() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let save = |note: Value| json!({"action":"save","note":note});
    let owner = post(&api, json!({"action":"search"}), None, StatusCode::OK).await;
    let scope_id = owner["scope_id"].as_str().unwrap().to_owned();

    let saved = post(&api, save(json!({"title":"Fila","body":"Ordem de chegada."})), Some(SID), StatusCode::OK).await;
    let listed = places(&api, false, StatusCode::OK).await;
    let listed = listed["projects"].as_array().unwrap().iter().find(|p| p["id"] == scope_id).expect("projeto na lista");
    let expected = json!({"id": scope_id, "label": listed["label"]});
    assert_eq!(saved["project"], expected);
    assert_eq!(listed["label"], "alpha");
    let id = saved["note"]["id"].as_str().unwrap();
    let read = post(&api, json!({"action":"read","id":id}), Some(SID), StatusCode::OK).await;
    assert_eq!(read["project"], expected);
    let edited = post(&api, save(json!({"id":id,"expected_revision":1,"title":"Fila","body":"Ordem."})), Some(SID), StatusCode::OK).await;
    assert_eq!(edited["project"], expected);

    let personal = post(&api, save(json!({"title":"Sem emojis","body":"Nunca.","layer":"pessoal"})), Some(SID), StatusCode::OK).await;
    assert!(personal.get("project").is_none(), "{personal}");
    let read = post(&api, json!({"action":"read","id":personal["note"]["id"]}), Some(SID), StatusCode::OK).await;
    assert!(read.get("project").is_none(), "{read}");
    let found = post(&api, json!({"action":"search","query":"fila"}), Some(SID), StatusCode::OK).await;
    assert!(found.get("project").is_none(), "{found}");
}

#[tokio::test]
async fn memory_layer_history_marks_the_conversation_as_exposed() {
    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let hangar = tmp.path().join(".hangar");
    let personal = hangar_memory::layer::open(&hangar.join("memory"), hangar_memory::layer::Layer::Personal).unwrap();
    for (expected_revision, body) in [(0, "Sem emojis."), (1, "Nunca usar emojis.")] {
        personal
            .save(hangar_memory::store::Draft {
                id: Some("decisions/sem-emojis".into()),
                expected_revision,
                title: "Sem emojis".into(),
                body: body.into(),
                kind: hangar_memory::store::Kind::Decision,
                ..Default::default()
            })
            .unwrap();
    }
    // A versão que não pode ser lida sai marcada e não esconde a outra.
    fs::write(personal.path().join(".git/refs/hangar/notes/decisions/sem-emojis/rev/1"), "1".repeat(40)).unwrap();
    let history = post(&api, json!({"action":"history","id":"pessoal:decisions/sem-emojis"}), Some(SID), StatusCode::OK).await;
    assert_eq!(history["notes"][0]["body"], "Nunca usar emojis.");
    assert_eq!(history["unreadable"], json!([1]));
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
    assert_eq!(harness["summary_effort"], Value::Null);

    let effort = |level: &str| Some(json!({"enabled": true, "summary_effort": level}));
    assert_eq!(config_request(&app, effort("high"), StatusCode::OK).await["summary_effort"], "high");
    assert_eq!(config_request(&app, effort(""), StatusCode::OK).await["summary_effort"], Value::Null);

    // Tela aberta antes de a memória ser desligada: trocar o esforço não a religa.
    config_request(&app, Some(json!({"enabled": false})), StatusCode::OK).await;
    config_request(&app, effort("high"), StatusCode::CONFLICT).await;
    config_request(&app, Some(json!({"enabled": true})), StatusCode::OK).await;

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
    assert!(matches!(super::bench_session(home.path(), "quebrado"), Err(super::Error::Unavailable)));
    let key = "ab".repeat(16);
    fs::write(sidecars.join("semregistro.json"), json!({"name": "semregistro", "key": key, "cwd": "/w", "session_id": "55555555-5555-4555-8555-555555555555"}).to_string()).unwrap();
    let record = crate::session_open::record::path(home.path(), &key).unwrap();
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, "{").unwrap();
    assert!(matches!(super::bench_session(home.path(), "semregistro"), Err(super::Error::Unavailable)));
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

async fn places(app: &Router, agent: bool, expected: StatusCode) -> Value {
    let mut request = Request::get("/api/memory/places");
    if agent {
        request = request.header("x-hangar-key", KEY).header("x-hangar-session", NAME);
    }
    let response = app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, expected, "{body}");
    body
}

fn place_note(title: &str) -> hangar_memory::store::Draft {
    hangar_memory::store::Draft {
        title: title.into(),
        body: format!("Corpo de {title}."),
        ..Default::default()
    }
}

#[tokio::test]
async fn memory_places_list_projects_layers_and_team_drafts_only_to_the_owner() {
    use hangar_memory::{access, layer, project, settings};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = state(home);
    let hangar_dir = st.hangar_dir.clone();
    let root = hangar_dir.join("memory");
    let generation = settings::read(&hangar_dir).unwrap().generation;
    let save = |cwd: &Path, title: &str| {
        access::in_project(&hangar_dir, generation, cwd, |store| store.save(place_note(title))).unwrap();
    };
    let (alpha, beta) = (home.join("alpha"), home.join("beta"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&beta).unwrap();
    save(&alpha, "Fila");
    save(&beta, "Cache");
    save(&beta, "Porta");
    let beta_id = project::resolve(&root, &beta).unwrap();
    settings::pause(&root, &beta_id, true).unwrap();
    // Registro de antes da pasta gravada: o projeto foi aberto só pelo rótulo.
    let old_id = hangar_core::ids::sha256_hex(b"antigo");
    project::open_store_with_label(&root, &old_id, Some("antigo")).unwrap().save(place_note("Velha")).unwrap();
    layer::open(&root, layer::Layer::Personal).unwrap().save(place_note("Tom")).unwrap();
    let team = root.join("team-local");
    fs::create_dir_all(&team).unwrap();
    fs::write(team.join(format!("{beta_id}.json")), r#"{"binding":null,"draft":{"id":null,"expected_revision":0,"title":"x","body":"y","rationale":"","applies_to":""},"preview":null}"#).unwrap();
    fs::write(team.join(format!("{old_id}.json")), r#"{"binding":null,"draft":null,"preview":null}"#).unwrap();
    fs::write(team.join(format!("{beta_id}.source.json")), r#"{"draft":{}}"#).unwrap();
    // Dois projetos na mesma memória da empresa aparecem uma vez só.
    let alpha_id = project::resolve(&root, &alpha).unwrap();
    let binding = |name: &str, project: &str| {
        json!({"binding":{"name":name,"card":{"org":"acme","project":project,"owner":"dono","address":"https://acme.example"},
            "hosted":false,"account":"dono"},"draft":null,"preview":null})
        .to_string()
    };
    fs::write(team.join(format!("{alpha_id}.json")), binding("wiki", &"a".repeat(64))).unwrap();
    let other_id = hangar_core::ids::sha256_hex(b"outro");
    fs::write(team.join(format!("{other_id}.json")), binding("wiki", &"b".repeat(64))).unwrap();

    let api = super::router(Arc::new(st));
    let body = places(&api, false, StatusCode::OK).await;
    assert_eq!(body["layers"], json!([{"id":"pessoal","count":1},{"id":"conhecimento","count":0}]));
    assert_eq!(body["team"], json!({"drafts":1,"orgs":[{"org":"acme","org_name":"acme","name":"wiki"}]}));
    assert_eq!(body["semantic"], json!({"state":"off","indexed":0,"total":0}));
    assert_eq!((&body["team_supported"], &body["sync_supported"]), (&json!(false), &json!(false)));
    assert_eq!(body["storage_dir"], json!(root.join("private").to_string_lossy()));
    let projects = body["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 3, "{projects:?}");
    let find = |label: &str| projects.iter().find(|p| p["label"] == label).unwrap();
    let (a, b, old) = (find("alpha"), find("beta"), find("antigo"));
    assert_eq!((&a["count"], &b["count"], &old["count"]), (&json!(1), &json!(2), &json!(1)));
    assert_eq!((&a["paused"], &b["paused"]), (&json!(false), &json!(true)));
    assert_eq!(a["path"], json!(hangar_core::account_env::display_account_path(&alpha.canonicalize().unwrap())));
    assert!(old.get("path").is_none(), "registro antigo aparece sem caminho");
    let when = |p: &Value| chrono::DateTime::parse_from_rfc3339(p["last_at"].as_str().unwrap()).unwrap();
    assert!(projects.iter().all(|p| p["dir"].is_string()));
    assert!(projects.windows(2).all(|w| when(&w[0]) >= when(&w[1])), "{projects:?}");

    // Nota nova muda o carimbo do store: a contagem guardada não é reaproveitada.
    save(&alpha, "Outra");
    let again = places(&api, false, StatusCode::OK).await;
    assert_eq!(again["projects"][0]["label"], "alpha");
    assert_eq!(again["projects"][0]["count"], 2);

    // Ligada sem chave: vale para todos os projetos, e o pausado não conta notas.
    settings::set_semantic_all(&hangar_dir, true, false).unwrap();
    let semantic = places(&api, false, StatusCode::OK).await;
    assert_eq!(semantic["semantic"], json!({"state":"no_key","indexed":0,"total":0}));

    assert_eq!(places(&api, true, StatusCode::FORBIDDEN).await["code"], "memory_private");
    settings::set(&hangar_dir, false).unwrap();
    assert_eq!(places(&api, false, StatusCode::FORBIDDEN).await["code"], "memory_disabled");
}

#[tokio::test]
async fn memory_places_rank_a_project_read_by_an_agent_and_skip_a_broken_draft() {
    use hangar_memory::layer::Layer;
    use hangar_memory::{access, project, settings, usage};

    // Depois de qualquer nota gravada agora: o uso do agente é o movimento mais novo.
    const READ_AT: i64 = 4_102_444_800;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = state(home);
    let hangar_dir = st.hangar_dir.clone();
    let root = hangar_dir.join("memory");
    let generation = settings::read(&hangar_dir).unwrap().generation;
    let (alpha, beta) = (home.join("alpha"), home.join("beta"));
    for (cwd, title) in [(&alpha, "Fila"), (&beta, "Cache")] {
        fs::create_dir_all(cwd).unwrap();
        access::in_project(&hangar_dir, generation, cwd, |store| store.save(place_note(title))).unwrap();
    }
    let alpha_id = project::resolve(&root, &alpha).unwrap();
    let read = usage::Event {
        at: READ_AT,
        project: alpha_id.clone(),
        provider: "claude".into(),
        action: usage::Action::Read,
        result: usage::Outcome::Hit,
        layer: Layer::Project,
        note_ids: Vec::new(),
        hits: 1,
        label: None,
    };
    usage::record(&root, &read).unwrap();
    let team = root.join("team-local");
    fs::create_dir_all(&team).unwrap();
    fs::write(team.join(format!("{alpha_id}.json")), "{corrompido").unwrap();

    let api = super::router(Arc::new(st));
    let body = places(&api, false, StatusCode::OK).await;
    assert_eq!(body["team"], json!({"drafts":0,"orgs":[]}));
    assert_eq!(body["projects"][0]["label"], "alpha", "{body}");
    let at = chrono::DateTime::parse_from_rfc3339(body["projects"][0]["last_at"].as_str().unwrap()).unwrap();
    assert_eq!(at.timestamp(), READ_AT);
}

async fn place_post(app: &Router, payload: Value, from: Option<&str>, agent: bool, expected: StatusCode) -> Value {
    let mut request = Request::post("/api/memory/place").header("content-type", "application/json");
    if agent {
        request = request.header("x-hangar-key", KEY).header("x-hangar-session", NAME);
    }
    if let Some(from) = from {
        request = request.extension(axum::extract::ConnectInfo(from.parse::<std::net::SocketAddr>().unwrap()));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, expected, "{body}");
    body
}

/// Projeto `alpha` com as notas dadas, gravadas sem sessão; devolve o estado e o id do projeto.
fn place_project(home: &Path, titles: &[&str]) -> (AppState, String) {
    use hangar_memory::{access, project, settings};

    let st = state(home);
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let alpha = home.join("alpha");
    fs::create_dir_all(&alpha).unwrap();
    for title in titles {
        access::in_project(&st.hangar_dir, generation, &alpha, |store| store.save(place_note(title))).unwrap();
    }
    let id = project::resolve(&st.hangar_dir.join("memory"), &alpha).unwrap();
    (st, id)
}

fn agent_read(project: &str, id: &str, at: i64) -> hangar_memory::usage::Event {
    use hangar_memory::layer::Layer;
    use hangar_memory::usage;

    usage::Event {
        at,
        project: project.into(),
        provider: "claude".into(),
        action: usage::Action::Read,
        result: usage::Outcome::Hit,
        layer: Layer::Project,
        note_ids: vec![id.into()],
        hits: 1,
        label: None,
    }
}

#[tokio::test]
async fn memory_place_owner_lists_reads_pins_and_forgets_a_project_without_a_session() {
    use hangar_memory::usage;

    let tmp = tempfile::tempdir().unwrap();
    let (st, project) = place_project(tmp.path(), &["Fila", "Cache", "Porta"]);
    let root = st.hangar_dir.join("memory");
    let api = super::router(Arc::new(st));
    let place = format!("projeto:{project}");
    let ask = |extra: Value| {
        let mut body = json!({"place": place});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        body
    };

    let all = place_post(&api, ask(json!({"action":"list"})), None, false, StatusCode::OK).await;
    assert_eq!((&all["total"], &all["paused"], &all["search_mode"]), (&json!(3), &json!(false), &json!("text")));
    assert!(all.get("next_offset").is_none(), "{all}");
    assert!(all.get("total_capped").is_none(), "sem texto a lista é completa: {all}");
    let id_of = |title: &str| {
        all["notes"].as_array().unwrap().iter().find(|n| n["title"] == title).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let cache = id_of("Cache");
    assert!(all["notes"].as_array().unwrap().iter().all(|n| n["uses"]["reads"] == 0));
    usage::record(&root, &agent_read(&project, &cache, 4_102_444_800)).unwrap();

    let first = place_post(&api, ask(json!({"action":"list","limit":2})), None, false, StatusCode::OK).await;
    assert_eq!((first["notes"].as_array().unwrap().len(), &first["next_offset"]), (2, &json!(2)));
    let rest = place_post(&api, ask(json!({"action":"list","limit":2,"offset":2})), None, false, StatusCode::OK).await;
    assert_eq!(rest["notes"].as_array().unwrap().len(), 1);
    assert!(rest.get("next_offset").is_none());

    let used = place_post(&api, ask(json!({"action":"list","sort":"used"})), None, false, StatusCode::OK).await;
    assert_eq!(used["notes"][0]["id"], cache);
    assert_eq!(used["notes"][0]["uses"]["reads"], 1);
    assert_eq!(used["notes"][0]["uses"]["last_provider"], "claude");
    let never = place_post(&api, ask(json!({"action":"list","sort":"never"})), None, false, StatusCode::OK).await;
    assert_eq!(never["total"], 2);
    assert!(never["notes"].as_array().unwrap().iter().all(|n| n["id"] != cache.as_str()));
    let found = place_post(&api, ask(json!({"action":"search","query":"Cache"})), None, false, StatusCode::OK).await;
    assert_eq!(found["notes"][0]["id"], cache);
    assert_eq!(found["notes"][0]["uses"]["reads"], 1);
    let queried = place_post(&api, ask(json!({"action":"list","query":"Cache"})), None, false, StatusCode::OK).await;
    assert_eq!((&queried["notes"][0]["id"], &queried["total_capped"]), (&json!(cache), &json!(false)));

    let read = place_post(&api, ask(json!({"action":"read","id":cache})), None, false, StatusCode::OK).await;
    let file = PathBuf::from(read["file"].as_str().unwrap());
    assert!(file.is_file() && file.ends_with(format!("{cache}.md")), "{read}");
    assert_eq!(read["uses"]["reads"], 1);
    assert_eq!(read["uses"]["days"].as_array().unwrap().len(), 7);
    let history = place_post(&api, ask(json!({"action":"history","id":cache})), None, false, StatusCode::OK).await;
    assert_eq!(history["notes"].as_array().unwrap().len(), 1);

    let stale = ask(json!({"action":"pin","id":cache,"pinned":true,"expected_revision":0}));
    assert_eq!(place_post(&api, stale, None, false, StatusCode::CONFLICT).await["code"], "memory_conflict");
    let pin = ask(json!({"action":"pin","id":cache,"pinned":true,"expected_revision":1}));
    let pinned = place_post(&api, pin, None, false, StatusCode::OK).await;
    assert_eq!((&pinned["note"]["pinned"], &pinned["note"]["revision"]), (&json!(true), &json!(2)));
    assert_eq!(pinned["note"]["body"], "Corpo de Cache.");

    let unconfirmed = ask(json!({"action":"forget","id":cache,"expected_revision":2}));
    place_post(&api, unconfirmed, None, false, StatusCode::BAD_REQUEST).await;
    let forget = ask(json!({"action":"forget","id":cache,"expected_revision":2,"confirm":true}));
    assert_eq!(place_post(&api, forget, None, false, StatusCode::OK).await["deleted"], true);
    place_post(&api, ask(json!({"action":"read","id":cache})), None, false, StatusCode::NOT_FOUND).await;
    let forgot = &usage::recent(&root, 1).unwrap()[0];
    assert_eq!((forgot.provider.as_str(), forgot.action), (usage::OWNER, usage::Action::Forget));
    assert_eq!(forgot.label.as_deref(), Some("Cache"));

    let teach = ask(json!({"action":"save","note":{"title":"Regra","body":"Sempre em fila.","kind":"decision"}}));
    let taught = place_post(&api, teach, None, false, StatusCode::OK).await;
    assert_eq!(taught["note"]["kind"], "decision");
    let saved = &usage::recent(&root, 1).unwrap()[0];
    assert_eq!((saved.provider.as_str(), saved.action), (usage::OWNER, usage::Action::Save));
    let decisions = place_post(&api, ask(json!({"action":"list","kind":"decision"})), None, false, StatusCode::OK).await;
    assert_eq!(decisions["total"], 1);
    assert_eq!(decisions["notes"][0]["title"], "Regra");

    let pause = ask(json!({"action":"pause","paused":true}));
    let paused = place_post(&api, pause, None, false, StatusCode::OK).await;
    assert_eq!(paused["paused"], true);
    assert!(paused["semantic"].is_object(), "a pausa responde como o caminho com sessão: {paused}");
    assert_eq!(place_post(&api, ask(json!({"action":"list"})), None, false, StatusCode::OK).await["paused"], true);
    let export = place_post(&api, ask(json!({"action":"export"})), None, false, StatusCode::OK).await;
    assert!(export["markdown"].as_str().unwrap().contains("Regra"));
}

#[tokio::test]
async fn memory_place_unknown_projects_layer_ids_and_bad_places_are_refused() {
    use hangar_memory::layer::Layer;

    let tmp = tempfile::tempdir().unwrap();
    let (st, _) = place_project(tmp.path(), &["Fila"]);
    let api = super::router(Arc::new(st));
    let missing = hangar_core::ids::sha256_hex(b"nenhum");
    let layer_id = Layer::Personal.id().unwrap();
    for place in [format!("projeto:{missing}"), format!("projeto:{layer_id}"), "projeto:abc".to_owned()] {
        let body = json!({"place": place, "action": "list"});
        let refused = place_post(&api, body, None, false, StatusCode::FORBIDDEN).await;
        assert_eq!(refused["code"], "memory_unknown_project");
    }
    for place in [json!("projeto"), json!("outra"), json!(null)] {
        place_post(&api, json!({"place": place, "action": "list"}), None, false, StatusCode::BAD_REQUEST).await;
    }
}

#[tokio::test]
async fn memory_place_layers_save_list_read_pin_forget_and_import() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(tmp.path());
    let private = st.hangar_dir.join("memory/private");
    let api = super::router(Arc::new(st));

    let save = json!({"place":"pessoal","action":"save","note":{"title":"Tom","body":"Responder em português."}});
    let saved = place_post(&api, save, None, false, StatusCode::OK).await;
    let id = saved["note"]["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("pessoal:"), "{saved}");
    let listed = place_post(&api, json!({"place":"pessoal","action":"list"}), None, false, StatusCode::OK).await;
    assert_eq!((&listed["total"], &listed["notes"][0]["id"]), (&json!(1), &json!(id)));
    assert_eq!(listed["notes"][0]["layer"], "pessoal");
    assert!(listed.get("paused").is_none());

    let read = place_post(&api, json!({"place":"pessoal","action":"read","id":id}), None, false, StatusCode::OK).await;
    let file = PathBuf::from(read["file"].as_str().unwrap());
    assert!(file.starts_with(private.join("_pessoal")) && file.is_file(), "{read}");
    let unqualified = id.trim_start_matches("pessoal:");
    let wrong = json!({"place":"pessoal","action":"read","id":unqualified});
    place_post(&api, wrong, None, false, StatusCode::BAD_REQUEST).await;

    let pin = json!({"place":"pessoal","action":"pin","id":id,"pinned":true,"expected_revision":1});
    let pinned = place_post(&api, pin, None, false, StatusCode::OK).await;
    assert_eq!((&pinned["note"]["id"], &pinned["note"]["pinned"]), (&json!(id), &json!(true)));
    let forget = json!({"place":"pessoal","action":"forget","id":id,"expected_revision":2,"confirm":true});
    assert_eq!(place_post(&api, forget, None, false, StatusCode::OK).await["deleted"], true);
    let empty = place_post(&api, json!({"place":"pessoal","action":"list"}), None, false, StatusCode::OK).await;
    assert_eq!(empty["total"], 0);

    let no_topic = json!({"place":"conhecimento","action":"save","note":{"title":"Xwin","body":"Compila."}});
    place_post(&api, no_topic, None, false, StatusCode::BAD_REQUEST).await;
    let topic = json!({"place":"conhecimento","action":"save","note":{"title":"Xwin","body":"Compila.","topic":"rust"}});
    let known = place_post(&api, topic, None, false, StatusCode::OK).await;
    assert!(known["note"]["id"].as_str().unwrap().starts_with("conhecimento:rust/"), "{known}");
    let pause = json!({"place":"conhecimento","action":"pause","paused":true});
    place_post(&api, pause, None, false, StatusCode::BAD_REQUEST).await;
    let sync = json!({"place":"pessoal","action":"sync","command":{"op":"status"}});
    let refused = place_post(&api, sync, Some("127.0.0.1:2200"), false, StatusCode::BAD_REQUEST).await;
    assert_eq!(refused["code"], "memory_invalid");

    let md = "# cargo xwin\n\nCompila para Windows.";
    let preview = json!({"place":"conhecimento","action":"preview","topic":"rust","markdown":md});
    let preview = place_post(&api, preview, None, false, StatusCode::OK).await;
    assert_eq!(preview["entries"][0]["id"], "rust/cargo-xwin");
    let import = json!({"place":"conhecimento","action":"import","topic":"rust","markdown":md,
        "digest":preview["digest"],"selected":["rust/cargo-xwin"]});
    let imported = place_post(&api, import, None, false, StatusCode::OK).await;
    assert_eq!(imported["imported"], 1);
    let file = private.join("_conhecimento/rust/cargo-xwin.md");
    assert!(file.is_file());
    let undo = json!({"place":"conhecimento","action":"undo_import","batch":imported["batch"]});
    assert_eq!(place_post(&api, undo, None, false, StatusCode::OK).await["undone"], true);
    assert!(!file.exists());
}

#[tokio::test]
async fn memory_place_refuses_agents_in_every_action_and_other_devices_for_team_and_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, project) = place_project(tmp.path(), &["Fila"]);
    let api = super::router(Arc::new(st));
    let place = format!("projeto:{project}");
    let actions = [
        json!({"action":"list"}),
        json!({"action":"search","query":"Fila"}),
        json!({"action":"read","id":"notes/fila"}),
        json!({"action":"history","id":"notes/fila"}),
        json!({"action":"save","note":{"title":"X","body":"Y"}}),
        json!({"action":"forget","id":"notes/fila","expected_revision":1,"confirm":true}),
        json!({"action":"pin","id":"notes/fila","pinned":true,"expected_revision":1}),
        json!({"action":"pause","paused":true}),
        json!({"action":"export"}),
        json!({"action":"preview","markdown":"# A"}),
        json!({"action":"import","markdown":"# A","digest":"x","selected":[]}),
        json!({"action":"undo_import","batch":"x"}),
        json!({"action":"share","id":"notes/fila"}),
        json!({"action":"sync","command":{"op":"status"}}),
    ];
    for action in &actions {
        for target in [json!(place), json!("pessoal")] {
            let mut body = action.clone();
            body["place"] = target;
            let refused = place_post(&api, body, Some("127.0.0.1:2200"), true, StatusCode::FORBIDDEN).await;
            assert_eq!(refused["code"], "memory_private", "{action}");
        }
    }
    for action in [json!({"action":"share","id":"notes/fila"}), json!({"action":"sync","command":{"op":"status"}})] {
        let mut body = action;
        body["place"] = json!(place);
        let refused = place_post(&api, body.clone(), None, false, StatusCode::FORBIDDEN).await;
        assert_eq!(refused["code"], "memory_private");
        place_post(&api, body, Some("192.168.0.9:2200"), false, StatusCode::FORBIDDEN).await;
    }
}

#[tokio::test]
async fn memory_place_share_creates_the_team_draft_and_asks_before_replacing() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, project) = place_project(tmp.path(), &["Fila", "Cache"]);
    let api = super::router(Arc::new(st));
    let local = Some("127.0.0.1:2200");
    let place = format!("projeto:{project}");
    let listed = place_post(&api, json!({"place":place,"action":"list"}), None, false, StatusCode::OK).await;
    let id_of = |title: &str| listed["notes"].as_array().unwrap().iter().find(|n| n["title"] == title).unwrap()["id"].clone();

    let share = json!({"place":place,"action":"share","id":id_of("Fila")});
    let shared = place_post(&api, share, local, false, StatusCode::OK).await;
    assert_eq!(shared["draft"]["title"], "Fila", "{shared}");
    let drafts = Request::post("/api/memory/team")
        .extension(axum::extract::ConnectInfo("127.0.0.1:2200".parse::<std::net::SocketAddr>().unwrap()))
        .body(Body::from(json!({"command":"drafts"}).to_string()))
        .unwrap();
    let response = api.clone().oneshot(drafts).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let drafts: Value = serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let mine = drafts["drafts"].as_array().unwrap().iter().find(|d| d["project"] == project).unwrap();
    assert_eq!(mine["draft"]["title"], "Fila");
    assert_eq!(mine["draft"]["body"], "Corpo de Fila.");
    assert!(mine["source"].is_null(), "o dono preparou: {mine}");

    let again = json!({"place":place,"action":"share","id":id_of("Cache")});
    let exists = place_post(&api, again.clone(), local, false, StatusCode::CONFLICT).await;
    assert_eq!(exists["code"], "memory_team_draft_exists");
    let mut replace = again;
    replace["replace"] = json!(true);
    let replaced = place_post(&api, replace, local, false, StatusCode::OK).await;
    assert_eq!(replaced["draft"]["title"], "Cache");

    let layer = json!({"place":"pessoal","action":"share","id":"pessoal:notes/x"});
    place_post(&api, layer, local, false, StatusCode::BAD_REQUEST).await;
    let status = json!({"place":place,"action":"sync","command":{"op":"status"}});
    assert!(place_post(&api, status, local, false, StatusCode::OK).await["links"].is_array());
}

#[tokio::test]
async fn memory_place_read_counts_the_days_by_the_given_clock() {
    use hangar_memory::usage;

    // 15/01/2027, longe de virada de dia e de horário de verão.
    const NOW: i64 = 1_800_000_000;
    let tmp = tempfile::tempdir().unwrap();
    let (st, project) = place_project(tmp.path(), &["Fila"]);
    let root = st.hangar_dir.join("memory");
    let st = Arc::new(st);
    let listed = super::place::handle(
        st.clone(),
        json!({"place": format!("projeto:{project}"), "action": "list"}).as_object().unwrap().clone(),
        false,
        NOW,
    )
    .await;
    let listed: Value = serde_json::from_slice(&to_bytes(listed.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let id = listed["notes"][0]["id"].as_str().unwrap().to_owned();
    usage::record(&root, &agent_read(&project, &id, NOW - 86_400)).unwrap();
    usage::record(&root, &agent_read(&project, &id, NOW)).unwrap();
    usage::record(&root, &agent_read(&project, &id, NOW)).unwrap();

    let body = json!({"place": format!("projeto:{project}"), "action": "read", "id": id});
    let read = super::place::handle(st, body.as_object().unwrap().clone(), false, NOW).await;
    assert_eq!(read.status(), StatusCode::OK);
    let read: Value = serde_json::from_slice(&to_bytes(read.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(read["uses"]["reads"], 3);
    assert_eq!(read["uses"]["days"], json!([0, 0, 0, 0, 0, 1, 2]));
    assert_eq!(read["uses"]["last_at"], NOW);
}

#[tokio::test]
async fn memory_place_listing_with_text_says_when_the_search_hit_its_ceiling() {
    let tmp = tempfile::tempdir().unwrap();
    let titles: Vec<String> = (0..=100).map(|n| format!("Fila {n}")).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    let (st, project) = place_project(tmp.path(), &titles);
    let api = super::router(Arc::new(st));
    let body = json!({"place": format!("projeto:{project}"), "action": "list", "query": "Fila", "limit": 30});
    let listed = place_post(&api, body, None, false, StatusCode::OK).await;
    assert_eq!((&listed["total"], &listed["total_capped"]), (&json!(100), &json!(true)), "{}", listed["total"]);
    assert_eq!((listed["notes"].as_array().unwrap().len(), &listed["next_offset"]), (30, &json!(30)));
}

#[tokio::test]
async fn memory_http_owner_forget_drops_the_use_of_the_note() {
    use hangar_memory::usage;

    const AT: i64 = 1_800_000_000;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    headless(home, "alpha");
    let app = app(home);
    let root = home.join(".hangar").join("memory");
    let scope_id = post(&app, json!({"action":"search"}), None, StatusCode::OK).await["scope_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let save = json!({"action":"save","scope_id":scope_id,"note":{"title":"Fila","body":"Ordem de chegada.","expected_revision":0}});
    let id = post(&app, save, None, StatusCode::OK).await["note"]["id"].as_str().unwrap().to_owned();
    usage::record(&root, &agent_read(&scope_id, &id, AT)).unwrap();
    let forget = json!({"action":"forget","scope_id":scope_id,"id":id,"expected_revision":1,"confirm":true});
    assert_eq!(post(&app, forget, None, StatusCode::OK).await["deleted"], true);
    // O dono esquece sem o registro do agente: o ID reaproveitado não herda as leituras.
    let uses = usage::note_uses(&root, &scope_id, std::slice::from_ref(&id), AT).unwrap();
    assert_eq!(uses[&id].reads, 0);
}

#[tokio::test]
async fn memory_place_undo_import_drops_the_use_of_the_undone_notes() {
    use hangar_memory::layer::Layer;
    use hangar_memory::usage;

    const AT: i64 = 1_800_000_000;
    let tmp = tempfile::tempdir().unwrap();
    let st = state(tmp.path());
    let root = st.hangar_dir.join("memory");
    let api = super::router(Arc::new(st));
    let md = "# cargo xwin\n\nCompila para Windows.";
    let preview = json!({"place":"conhecimento","action":"preview","topic":"rust","markdown":md});
    let preview = place_post(&api, preview, None, false, StatusCode::OK).await;
    let import = json!({"place":"conhecimento","action":"import","topic":"rust","markdown":md,
        "digest":preview["digest"],"selected":["rust/cargo-xwin"]});
    let imported = place_post(&api, import, None, false, StatusCode::OK).await;
    let id = "conhecimento:rust/cargo-xwin".to_owned();
    let mut read = agent_read("p1", &id, AT);
    read.layer = Layer::Knowledge;
    usage::record(&root, &read).unwrap();
    let undo = json!({"place":"conhecimento","action":"undo_import","batch":imported["batch"]});
    assert_eq!(place_post(&api, undo, None, false, StatusCode::OK).await["undone"], true);
    let uses = usage::note_uses(&root, "p1", std::slice::from_ref(&id), AT).unwrap();
    assert_eq!(uses[&id].reads, 0);
}

#[tokio::test]
async fn memory_place_share_keeps_the_agent_that_wrote_the_summary() {
    use hangar_memory::{access, project, settings};

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = state(home);
    let generation = settings::read(&st.hangar_dir).unwrap().generation;
    let alpha = home.join("alpha");
    fs::create_dir_all(&alpha).unwrap();
    let mut note = place_note("Fila");
    note.evidence = Some(json!({"provider":"codex","conversation":"Revisão da fila"}).to_string());
    let saved = access::in_project(&st.hangar_dir, generation, &alpha, |store| store.save(note)).unwrap();
    let project = project::resolve(&st.hangar_dir.join("memory"), &alpha).unwrap();
    let api = super::router(Arc::new(st));
    let share = json!({"place": format!("projeto:{project}"), "action":"share","id": saved.id});
    place_post(&api, share, Some("127.0.0.1:2200"), false, StatusCode::OK).await;
    let drafts = Request::post("/api/memory/team")
        .extension(axum::extract::ConnectInfo("127.0.0.1:2200".parse::<std::net::SocketAddr>().unwrap()))
        .body(Body::from(json!({"command":"drafts"}).to_string()))
        .unwrap();
    let response = api.clone().oneshot(drafts).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let drafts: Value = serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    let mine = drafts["drafts"].as_array().unwrap().iter().find(|d| d["project"] == project).unwrap();
    assert_eq!(mine["source"], "codex", "{mine}");
}

#[tokio::test]
async fn memory_places_list_a_project_that_could_not_be_counted() {
    use hangar_memory::project;

    let tmp = tempfile::tempdir().unwrap();
    let (st, id) = place_project(tmp.path(), &["Fila"]);
    // Uma pasta no lugar da trava que a gravação deixou: ler as notas do projeto falha.
    let lock = project::project_dir(&st.hangar_dir.join("memory"), &id, None).unwrap().join(".hangar").join("store.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    let api = super::router(Arc::new(st));
    let body = places(&api, false, StatusCode::OK).await;
    assert_eq!((&body["projects"][0]["id"], &body["projects"][0]["count"]), (&json!(id), &json!(0)), "{body}");
}

#[tokio::test]
async fn memory_places_name_the_unreadable_note_until_it_is_repaired() {
    use hangar_memory::project;

    let tmp = tempfile::tempdir().unwrap();
    let (st, id) = place_project(tmp.path(), &["Fila", "Cache"]);
    let file = project::project_dir(&st.hangar_dir.join("memory"), &id, None).unwrap().join("notes/fila.md");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(&file, "Texto sem cabeçalho.").unwrap();
    let api = super::router(Arc::new(st));
    for _ in 0..2 {
        let body = places(&api, false, StatusCode::OK).await;
        assert_eq!(body["projects"][0]["count"], 1, "{body}");
        assert_eq!(body["projects"][0]["unreadable"], json!([{"id":"notes/fila","reason":"no_header"}]));
        assert!(body["layers"][0].get("unreadable").is_none(), "{body}");
    }
    let export = json!({"place":format!("projeto:{id}"),"action":"export"});
    let refused = place_post(&api, export, None, false, StatusCode::CONFLICT).await;
    assert_eq!(refused["detail"]["code"], "memory_note_unreadable");
    assert_eq!(refused["detail"]["params"]["note"], "notes/fila");
    assert!(refused["detail"]["msg"].as_str().unwrap().contains("notes/fila"), "{refused}");
    fs::write(&file, original).unwrap();
    let body = places(&api, false, StatusCode::OK).await;
    assert_eq!(body["projects"][0]["count"], 2, "{body}");
    assert!(body["projects"][0].get("unreadable").is_none(), "{body}");
}

#[tokio::test]
async fn memory_brief_and_search_go_on_without_a_layer_that_fails() {
    use hangar_memory::layer::{Layer, open};

    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let api = app(tmp.path());
    let root = tmp.path().join(".hangar/memory");
    let personal = open(&root, Layer::Personal).unwrap();
    personal.save(place_note("Tom das respostas")).unwrap();
    let note = json!({"title":"Fila do projeto","body":"A fila grava em lote."});
    post(&api, json!({"action":"save","note":note}), Some(SID), StatusCode::OK).await;
    let lock = personal.path().join(".hangar/store.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();

    let start = post(&api, json!({"action":"brief"}), Some(SID), StatusCode::OK).await;
    assert!(start["context"].as_str().unwrap().contains("Fila do projeto"), "{start}");
    let found = post(&api, json!({"action":"search","query":"fila"}), Some(SID), StatusCode::OK).await;
    assert_eq!(found["notes"][0]["id"], "notes/fila-do-projeto", "{found}");
    let note = json!({"title":"Fila por lote","body":"Outra regra da fila."});
    let saved = post(&api, json!({"action":"save","note":note}), Some(SID), StatusCode::OK).await;
    assert_eq!(saved["related"][0]["id"], "notes/fila-do-projeto", "{saved}");
}

