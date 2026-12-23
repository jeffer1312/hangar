use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use hangar_dream::config::Config as DreamConfig;
use serde_json::{json, Value};

use crate::accounts::{environment::AccountEnvironment, AccountService};
use crate::auth::TrustedHosts;
use crate::config::Config;
use crate::routes::AppState;

pub(super) static TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) fn state(home: &std::path::Path) -> Arc<AppState> {
    let address: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let mut state = AppState::new(Config {
        listen: address,
        internal_secret: "fixture-internal".into(),
        auth_token: "fixture-owner".into(),
        log_path: None,
        trusted: TrustedHosts::parse("127.0.0.1"),
    });
    state.accounts = AccountService::new(AccountEnvironment::from_map(
        [("HOME".into(), home.to_string_lossy().into_owned()), ("USERPROFILE".into(), home.to_string_lossy().into_owned())].into(),
    ));
    state.hangar_dir = home.join(".hangar");
    Arc::new(state)
}

pub(super) async fn call(st: &Arc<AppState>, method: &str, uri: &str, body: Value) -> (u16, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", "Bearer fixture-owner")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = super::routes::route(st.clone(), "127.0.0.1:1".parse().unwrap(), req).await;
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn dreamer_is(st: &AppState, machine: &str) {
    DreamConfig { machine: machine.into(), ..DreamConfig::default() }.save(&super::Paths::of(st).config()).unwrap();
}

#[tokio::test]
async fn only_the_registered_dreamer_writes_memory_and_only_over_what_it_read() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    dreamer_is(&st, "vps");
    let empty = hangar_dream::memory::digest(&Default::default());
    let root = home.path().join("proj").to_string_lossy().into_owned();
    let put = |from: &str, digest: &str| json!({"root": root,"files": {"MEMORY.md": "- [a](a.md) — x\n", "a.md": "fato"}, "expect_digest": digest, "from_machine": from});

    let (status, body) = call(&st, "PUT", "/api/dream/memory", put("notebook", &empty)).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["detail"]["code"], "dream_not_dreamer", "{body}");

    let (status, body) = call(&st, "PUT", "/api/dream/memory", put("vps", "velho")).await;
    assert_eq!(status, 409, "{body}");

    let (status, body) = call(&st, "PUT", "/api/dream/memory", put("vps", &empty)).await;
    assert_eq!(status, 200, "{body}");
    let dir = hangar_dream::project::memory_dir(&home.path().join(".claude"), std::path::Path::new(&root));
    assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "fato");

    let query: String = form_urlencoded::byte_serialize(root.as_bytes()).collect();
    let (status, body) = call(&st, "GET", &format!("/api/dream/memory?root={query}"), Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body["files"]["a.md"], "fato");
}

#[tokio::test]
async fn config_masks_the_key_and_keeps_it_when_the_mask_comes_back() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (status, body) = call(&st, "PUT", "/api/dream/config", json!({"api_key": "chave-de-teste-segredo-1234", "enabled": true})).await;
    assert_eq!(status, 200, "{body}");
    let masked = body["api_key"].as_str().unwrap().to_string();
    assert!(!masked.contains("segredo"));
    let (status, _) = call(&st, "PUT", "/api/dream/config", json!({"api_key": masked, "hour": "02:30"})).await;
    assert_eq!(status, 200);
    let saved = DreamConfig::load(&super::Paths::of(&st).config()).unwrap();
    assert_eq!(saved.api_key, "chave-de-teste-segredo-1234");
    assert_eq!(saved.hour, "02:30");
    let (status, body) = call(&st, "PUT", "/api/dream/config", json!({"hour": "25:00"})).await;
    assert_eq!(status, 422, "{body}");
}

#[tokio::test]
async fn config_keeps_the_model_and_effort_and_an_empty_effort_goes_back_to_the_default() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (status, body) = call(&st, "GET", "/api/dream/config", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["model"], &body["effort"]), (&json!("sonnet"), &Value::Null));
    assert!(body["models"].as_array().unwrap().iter().any(|m| m["id"] == "sonnet"));

    let (status, body) = call(&st, "PUT", "/api/dream/config", json!({"model": "opus", "effort": "high"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["model"], &body["effort"]), (&json!("opus"), &json!("high")));
    let (status, body) = call(&st, "PUT", "/api/dream/config", json!({"effort": "enorme"})).await;
    assert_eq!(status, 422, "{body}");
    let (status, body) = call(&st, "PUT", "/api/dream/config", json!({"effort": ""})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["model"], &body["effort"]), (&json!("opus"), &Value::Null));
}

#[tokio::test]
async fn state_writes_check_the_round_inside_the_state_lock() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    // Outra gravação do estado no meio, presa na trava até o teste soltar.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        super::with_state_lock(|| {
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        })
    });
    held_rx.recv().unwrap();
    let mut dismiss = Box::pin(call(&st, "POST", "/api/dream/suggestions/dismiss", json!({"index": 0})));
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(dismiss.as_mut().poll(cx))).await;
    assert!(first.is_pending(), "a rota gravou sem esperar a trava");
    // A rodada marca enquanto a rota espera: a conferência feita dentro da trava a vê.
    *super::RUNNING.lock().unwrap() = Some("20261217-010000-abcd".into());
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    let (status, body) = dismiss.await;
    *super::RUNNING.lock().unwrap() = None;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_running", "{body}");
    assert!(!super::Paths::of(&st).state().exists());
}

/// O Desfazer da memória privada confere a rodada dentro da tarefa que restaura, sob a trava do estado:
/// a rodada que marca depois da conferência inicial ainda o barra.
#[tokio::test]
async fn private_undo_checks_the_round_inside_the_restore() {
    use super::round::{save_record, RunRecord};
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    hangar_memory::settings::set(&st.hangar_dir, true).unwrap();
    let run_id = "20261217-020000-abcd";
    let record = RunRecord {
        run_id: run_id.into(),
        project: format!("memory:{}", "a".repeat(64)),
        at: chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 12, 17, 2, 0, 0).unwrap(),
        cost_usd: 0.0,
        places: Vec::new(),
        cursors_before: Default::default(),
        last_dream_before: None,
        deferred_before: Default::default(),
        swept: Vec::new(),
        dropped_before: Default::default(),
        dropped: Vec::new(),
        criteria_version: 0,
    };
    save_record(&super::Paths::of(&st), &record).unwrap();
    let uri = format!("/api/dream/runs/{run_id}/undo");
    let mut undo = Box::pin(call(&st, "POST", &uri, Value::Null));
    // O primeiro passo passa pela conferência de entrada e para na leitura dos registros.
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(undo.as_mut().poll(cx))).await;
    assert!(first.is_pending());
    *super::RUNNING.lock().unwrap() = Some("20261217-030000-abcd".into());
    let (status, body) = undo.await;
    *super::RUNNING.lock().unwrap() = None;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_running", "{body}");
}

#[test]
fn undo_of_the_user_file_tells_no_pass_from_unreadable_record() {
    use super::round::{USER_AFTER, USER_BEFORE};
    use super::routes::undo_user_local;
    let tmp = tempfile::tempdir().unwrap();
    let record = tmp.path().join("run");
    let target = tmp.path().join("rules").join("memoria.md");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();

    // Rodada sem a passada do usuário: nada a desfazer.
    assert_eq!(undo_user_local(&record, &target), Ok(None));

    // Registro que existe mas não se lê é falha, não "nada a desfazer".
    std::fs::create_dir_all(record.join(USER_BEFORE)).unwrap();
    std::fs::write(record.join(USER_AFTER), "depois").unwrap();
    assert_eq!(undo_user_local(&record, &target), Err("dream_io".into()));
    std::fs::remove_dir(record.join(USER_BEFORE)).unwrap();

    std::fs::write(record.join(USER_BEFORE), "antes").unwrap();
    std::fs::write(&target, "mexido depois").unwrap();
    assert_eq!(undo_user_local(&record, &target), Err("dream_memory_changed".into()));

    std::fs::write(&target, "depois").unwrap();
    assert_eq!(undo_user_local(&record, &target), Ok(Some(("antes".into(), "depois".into()))));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "antes");

    // O arquivo atual ilegível não vira vazio.
    std::fs::remove_file(&target).unwrap();
    std::fs::create_dir(&target).unwrap();
    assert_eq!(undo_user_local(&record, &target), Err("dream_io".into()));
}

#[test]
fn user_file_write_checks_what_it_expects_and_empty_removes() {
    use super::round::write_user_memory;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("rules").join("memoria.md");

    // Ausente conta como vazio; a pasta nasce junto.
    assert_eq!(write_user_memory(&target, "nova", Some("")), Ok(()));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "nova");

    assert_eq!(write_user_memory(&target, "outra", Some("velha")), Err("dream_memory_changed".into()));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "nova");

    assert_eq!(write_user_memory(&target, "", Some("nova")), Ok(()));
    assert!(!target.exists());
    assert_eq!(write_user_memory(&target, "", None), Ok(()));
}

#[tokio::test]
async fn peer_refuses_the_user_file_undo_when_it_changed() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    dreamer_is(&st, "vps");
    let target = home.path().join(".claude").join(super::round::USER_MEMORY_PATH);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "mexido aqui").unwrap();

    let (status, body) = call(&st, "PUT", "/api/dream/user-memory", json!({"content": "antes", "expect": "depois", "from_machine": "vps"})).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_memory_changed", "{body}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "mexido aqui");

    let (status, body) = call(&st, "PUT", "/api/dream/user-memory", json!({"content": "", "expect": "mexido aqui", "from_machine": "vps"})).await;
    assert_eq!(status, 200, "{body}");
    assert!(!target.exists());
}

#[tokio::test]
async fn state_writes_wait_for_the_round() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    *super::RUNNING.lock().unwrap() = Some("20261114-010000-abcd".into());
    let (status, body) = call(&st, "PUT", "/api/dream/project?id=git%3Aa%2Fb", json!({"enabled": false})).await;
    *super::RUNNING.lock().unwrap() = None;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_running", "{body}");
    assert!(!super::Paths::of(&st).state().exists());
}

#[test]
fn records_of_projects_with_the_same_clean_name_do_not_overwrite_each_other() {
    use super::round::{load_records, save_record, RunRecord};
    let tmp = tempfile::tempdir().unwrap();
    let paths = super::Paths { dir: tmp.path().to_path_buf() };
    let run_id = "20261114-010000-abcd";
    for project in ["git:a/b-c", "git:a/b/c"] {
        let record = RunRecord {
            run_id: run_id.into(),
            project: project.into(),
            at: chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 11, 14, 1, 0, 0).unwrap(),
            cost_usd: 0.0,
            places: Vec::new(),
            cursors_before: Default::default(),
            last_dream_before: None,
            deferred_before: Default::default(),
            swept: Vec::new(),
            dropped_before: Default::default(),
            dropped: Vec::new(),
            criteria_version: 0,
        };
        save_record(&paths, &record).unwrap();
    }
    let mut projects: Vec<String> = load_records(&paths, run_id, None).unwrap().0.into_iter().map(|r| r.project).collect();
    projects.sort();
    assert_eq!(projects, ["git:a/b-c", "git:a/b/c"]);
}

#[tokio::test]
async fn turning_the_dream_on_waits_for_the_next_hour() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let zone = chrono_tz::America::Sao_Paulo;
    // O horário de um minuto atrás: contar de ontem sonharia agora.
    let now = chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 11, 14, 12, 0, 0).unwrap();
    let hour = (now - chrono::Duration::minutes(1)).with_timezone(&zone).format("%H:%M").to_string();
    DreamConfig { enabled: true, hour, machine: super::this_machine(&st), ..DreamConfig::default() }.save(&super::Paths::of(&st).config()).unwrap();
    let wait = super::next_wait_at(&st, now, Some(zone)).unwrap().expect("esta máquina sonha");
    assert!(wait > std::time::Duration::from_secs(22 * 3600), "{wait:?}");
    // Ligado e sem fuso legível: tenta de novo, não desiste.
    assert_eq!(super::next_wait_at(&st, now, None), Err("dream_no_timezone".into()));
}

#[tokio::test]
async fn an_unreadable_config_asks_for_another_try_instead_of_turning_the_dream_off() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let now = chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 11, 14, 12, 0, 0).unwrap();
    let zone = Some(chrono_tz::UTC);
    // Sem configuração a máquina não sonha, e só uma mudança acorda o relógio.
    assert_eq!(super::next_wait_at(&st, now, zone), Ok(None));
    let config = super::Paths::of(&st).config();
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "{").unwrap();
    assert_eq!(super::next_wait_at(&st, now, zone), Err("dream_config_unreadable".into()));
    std::fs::remove_file(&config).unwrap();
    assert_eq!(super::next_wait_at(&st, now, zone), Ok(None));
}

#[test]
fn a_place_left_unwritten_is_named_with_code_and_machines() {
    use super::round::{place_failure, PlaceChange};
    let place = |machine: &str, error: Option<&str>| PlaceChange {
        machine: machine.into(),
        root: "/srv/proj".into(),
        dir: None,
        before: Default::default(),
        after: Default::default(),
        retired: Default::default(),
        written: error.is_none(),
        error: error.map(Into::into),
    };
    assert_eq!(place_failure(&[place("notebook", None), place("vps", None)]), None);
    assert_eq!(
        place_failure(&[place("notebook", None), place("vps", Some("dream_locked")), place("vps", Some("dream_io")), place("pc", Some("dream_peer_failed"))]),
        Some("dream_locked: pc, vps".into())
    );
    assert_eq!(place_failure(&[place("notebook", None), super::round::unread_place("pc", "/srv/proj")]), Some("dream_peer_failed: pc".into()));
}

#[test]
fn cursors_move_with_one_place_written_and_skip_the_deferred_sessions() {
    use super::round::{advancing, unread_place, Advance, PlaceChange, SessionRead};
    let written = PlaceChange { written: true, error: None, ..unread_place("notebook", "/srv/proj") };
    let names = |s: usize, n: usize| (0..n).map(|k| format!("s{s}-p{k}.txt")).collect::<Vec<_>>();
    let sessions = vec![
        // Três partes, a última adiada: anda até o fim da segunda e continua esperando.
        SessionRead { piece: 0, names: names(0, 3), end: 90, part_ends: vec![30, 60, 90] },
        SessionRead { piece: 3, names: names(1, 1), end: 12, part_ends: vec![12] },
        // Máquina que não diz onde as partes terminam: só anda inteira.
        SessionRead { piece: 5, names: names(2, 2), end: 40, part_ends: vec![] },
        // A primeira parte adiada: nada anda.
        SessionRead { piece: 6, names: names(3, 2), end: 50, part_ends: vec![25, 50] },
    ];
    let deferred: std::collections::BTreeSet<String> = ["s0-p2.txt", "s2-p1.txt", "s3-p0.txt"].map(String::from).into();
    // Máquina fora do ar não segura: a memória dela entra na próxima rodada.
    let places = [written, unread_place("pc", "/srv/proj")];
    assert_eq!(
        advancing(&places, &sessions, &deferred),
        [Advance { piece: 0, cursor: 60, whole: false }, Advance { piece: 3, cursor: 12, whole: true }]
    );
    // Nenhum lugar gravado: nada anda.
    assert!(advancing(&places[1..], &sessions, &deferred).is_empty());
}

#[tokio::test]
async fn run_now_is_refused_off_the_dreamer() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    dreamer_is(&st, "vps");
    let (status, body) = call(&st, "POST", "/api/dream/run", json!({})).await;
    assert_eq!(status, 409, "{body}");
}

#[tokio::test]
async fn stop_without_a_round_is_refused() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (status, body) = call(&st, "POST", "/api/dream/stop", json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["detail"]["code"], "dream_not_running", "{body}");
}

#[tokio::test]
async fn recorded_calls_show_steps_without_secrets_and_a_dead_round_reads_as_interrupted() {
    use hangar_dream::run::{CallKind, Observer};
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (run_id, project) = ("20261115-090000-abcd", "git:github.com/a/b");
    let work = home.path().join("work");
    let recorder = super::progress::Recorder::new(super::progress::calls_dir(&super::Paths::of(&st).runs(), run_id, project), &work, 0);
    let key = format!("sk-ant-api03-{}", "x".repeat(40));
    let write = json!({"type":"assistant","message":{"content":[
        {"type":"text","text":"Há um fato novo."},
        {"type":"tool_use","name":"Write","input":{"file_path": work.join("memory/deploy.md"), "content": format!("token {key}")}},
        {"type":"tool_use","name":"Grep","input":{"pattern": key.clone()}}]}});
    let read_result = json!({"type":"user","message":{"content":[{"type":"tool_result","content":"USER: conversa inteira"}]}});
    let done = recorder.started(CallKind::Analyzer, "s0-p0.txt", "claude-haiku-5-5", "PEDIDO");
    recorder.line(done, &write.to_string());
    recorder.line(done, &read_result.to_string());
    recorder.finished(done, Some(0.04), None);
    let open = recorder.started(CallKind::Organizer, "organizer", "claude-sonnet-5-5", "ORGANIZAR");

    let q = form_urlencoded::byte_serialize(project.as_bytes()).collect::<String>();
    let (status, body) = call(&st, "GET", &format!("/api/dream/runs/{run_id}/calls?project={q}"), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let calls = body["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0]["status"].as_str(), calls[0]["steps"].as_u64(), calls[0]["cost_usd"].as_f64()), (Some("done"), Some(3), Some(0.04)));
    assert!(calls[0].get("prompt").is_none(), "{body}");
    assert_eq!((calls[1]["status"].as_str(), calls[1]["error"].as_str()), (Some("failed"), Some("dream_interrupted")));

    let (status, body) = call(&st, "GET", &format!("/api/dream/runs/{run_id}/calls/{done}?project={q}"), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["prompt"], "PEDIDO");
    assert_eq!(body["steps"][0], json!({"kind": "text", "text": "Há um fato novo."}));
    assert_eq!(body["steps"][1]["target"], "memory/deploy.md");
    let text = body.to_string();
    assert!(!text.contains(&key) && !text.contains("conversa inteira"), "{text}");
    let (status, _) = call(&st, "GET", &format!("/api/dream/runs/{run_id}/calls/{}?project={q}", open + 7), Value::Null).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn an_unreadable_call_file_never_hides_the_other_calls() {
    use hangar_dream::run::{CallKind, Observer};
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (run_id, project) = ("20261115-090000-abcd", "git:github.com/a/b");
    let dir = super::progress::calls_dir(&super::Paths::of(&st).runs(), run_id, project);
    let recorder = super::progress::Recorder::new(dir.clone(), home.path(), 0);
    let done = recorder.started(CallKind::Analyzer, "s0-p0.txt", "claude-haiku-5-5", "PEDIDO");
    recorder.finished(done, Some(0.04), None);
    let open = recorder.started(CallKind::Organizer, "organizer", "claude-sonnet-5-5", "ORGANIZAR");
    std::fs::write(dir.join("90.json"), "{").unwrap();
    // Os passos não são texto: as chamadas continuam na lista e no detalhe.
    for n in [done, open] {
        std::fs::write(dir.join(format!("{n}.steps.jsonl")), [0xff, 0xfe]).unwrap();
    }

    let q = form_urlencoded::byte_serialize(project.as_bytes()).collect::<String>();
    let (status, body) = call(&st, "GET", &format!("/api/dream/runs/{run_id}/calls?project={q}"), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let listed: Vec<u64> = body["calls"].as_array().unwrap().iter().map(|c| c["n"].as_u64().unwrap()).collect();
    assert_eq!(listed, [done as u64, open as u64]);
    // Só a que ficou de fora conta: sem os passos, a chamada segue na lista.
    assert_eq!(body["unread"], 1);
    assert_eq!(std::fs::read(dir.join("90.json")).unwrap(), b"{");

    let (status, body) = call(&st, "GET", &format!("/api/dream/runs/{run_id}/calls/{done}?project={q}"), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["prompt"], &body["steps"]), (&json!("PEDIDO"), &json!([])));
    assert_eq!(body["meta"]["error"], "dream_steps_unreadable");
}

#[tokio::test]
async fn a_local_folder_with_an_unreadable_note_is_a_place_left_out_and_keeps_its_files() {
    use super::round::{advancing, no_place_error, read_local, unread_place, PlaceChange};
    let tmp = tempfile::tempdir().unwrap();
    let (good, bad) = (tmp.path().join("boa"), tmp.path().join("ruim"));
    for dir in [&good, &bad] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("a.md"), "regra").unwrap();
    }
    std::fs::write(bad.join("b.md"), [0xff, 0xfe]).unwrap();

    let (read, _) = read_local("notebook", "/srv/proj", &good).await.unwrap().unwrap();
    assert_eq!(read.before.len(), 1);
    let skipped = read_local("notebook", "/srv/proj", &bad).await.unwrap().unwrap_err();
    assert_eq!((skipped.written, skipped.error.as_deref()), (false, Some("dream_memory_unreadable")));
    assert!(skipped.before.is_empty() && skipped.after.is_empty());
    assert_eq!(std::fs::read(bad.join("b.md")).unwrap(), [0xff, 0xfe]);

    // A pasta boa gravada basta para o projeto seguir.
    let written = PlaceChange { written: true, ..read };
    let session = super::round::SessionRead { piece: 0, names: vec!["s0-p0.txt".into()], end: 9, part_ends: vec![9] };
    assert_eq!(advancing(&[written, skipped.clone()], &[session], &Default::default()).len(), 1);
    // Sem nenhuma, o motivo é a nota ilegível, não a falta de pasta.
    assert_eq!(no_place_error(&[unread_place("pc", "/srv/proj"), skipped]), "dream_memory_unreadable");
    assert_eq!(no_place_error(&[]), "dream_no_memory_place");
}

#[tokio::test(start_paused = true)]
async fn a_local_folder_that_fails_in_passing_is_read_again_and_then_fails_only_the_project() {
    use super::round::{read_local_with, LOCAL_READS};
    let dir = std::path::Path::new("/srv/memoria");
    let gone = || std::io::Error::from(std::io::ErrorKind::NotFound);

    // A nota sumiu entre a lista e a leitura; na segunda vez a pasta está inteira.
    let mut reads = 0;
    let read = read_local_with("notebook", "/srv/proj", dir, |_| {
        reads += 1;
        if reads == 1 { Err(gone()) } else { Ok(Default::default()) }
    })
    .await;
    assert!(read.unwrap().is_ok());
    assert_eq!(reads, 2);

    // Persistente não vira lugar de fora: o projeto falha e as conversas ficam para a próxima.
    let mut reads = 0;
    let failed = read_local_with("notebook", "/srv/proj", dir, |_| {
        reads += 1;
        Err(gone())
    })
    .await;
    assert_eq!(super::code_of(&failed.unwrap_err()), "dream_io");
    assert_eq!(reads, LOCAL_READS);
}

#[test]
fn note_counts_compare_before_and_after() {
    let before = std::collections::BTreeMap::from([("a.md".to_string(), "1".to_string()), ("b.md".to_string(), "2".to_string())]);
    let after = std::collections::BTreeMap::from([("a.md".to_string(), "1".to_string()), ("b.md".to_string(), "3".to_string()), ("c.md".to_string(), "4".to_string())]);
    assert_eq!(super::progress::NoteCounts::between(&before, &after), super::progress::NoteCounts { new: 1, changed: 1, removed: 0 });
}

#[test]
fn a_note_the_run_retired_counts_as_archived_in_the_history() {
    use super::round::{RunNotes, run_summaries};
    let tmp = tempfile::tempdir().unwrap();
    let paths = super::Paths { dir: tmp.path().to_path_buf() };
    let write = |run_id: &str, retired: Option<Value>| {
        let mut place = json!({"machine": "vps", "root": "/r", "dir": null, "written": true, "error": null,
            "before": {"mudou": "1", "saiu": "1", "igual": "1"}, "after": {"mudou": "v2", "saiu": "v2", "igual": "1", "nova": "v2"}});
        if let Some(retired) = retired {
            place["retired"] = retired;
        }
        let dir = paths.runs().join(run_id);
        std::fs::create_dir_all(&dir).unwrap();
        let record = json!({"run_id": run_id, "project": "git:a", "at": "2026-12-01T03:00:00Z", "cost_usd": 0.5, "places": [place]});
        std::fs::write(dir.join("a.json"), record.to_string()).unwrap();
    };
    // A criada e arquivada na mesma rodada segue como nova: o dono nunca a teve em vigor.
    write("20261201-030000-0002", Some(json!(["saiu", "nova"])));
    // Registro de antes do campo: a que saiu continua contada como mudada.
    write("20261201-030000-0001", None);
    let notes: Vec<RunNotes> = run_summaries(&paths, 0, false).unwrap().into_iter().map(|run| run.notes).collect();
    assert_eq!(notes, [RunNotes { new: 1, changed: 1, removed: 1 }, RunNotes { new: 1, changed: 2, removed: 0 }]);
}

#[test]
fn an_unreadable_dream_config_never_falls_back_to_the_central_key() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let keys = crate::api_keys::path(&st.hangar_dir);
    std::fs::create_dir_all(keys.parent().unwrap()).unwrap();
    let catalog = json!({"keys": [{"id": "central", "provider": "anthropic", "name": "Central", "secret": "chave-central-de-teste"}]});
    std::fs::write(&keys, catalog.to_string()).unwrap();
    assert_eq!(super::routes::anthropic_api_key(&st).as_deref(), Some("chave-central-de-teste"));
    // A limpeza da chave do Sonho pode estar no arquivo que não se lê.
    let config = super::Paths::of(&st).config();
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "{ilegível").unwrap();
    assert_eq!(super::routes::anthropic_api_key(&st), None);
}

#[tokio::test]
async fn runs_since_sum_the_written_notes_once_and_tolerate_a_record_without_places() {
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let runs = super::Paths::of(&st).runs();
    let write = |run_id: &str, name: &str, record: Value| {
        let dir = runs.join(run_id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), record.to_string()).unwrap();
    };
    let place = |machine: &str, written: bool| {
        json!({"machine": machine, "root": "/r", "dir": null, "before": {"a.md": "1", "b.md": "1"},
            "after": {"a.md": "2", "c.md": "1"}, "written": written, "error": null})
    };
    // A mesma memória gravada em duas máquinas conta uma vez; a que não gravou não conta.
    write("20261201-030000-0001", "a.json", json!({"run_id": "20261201-030000-0001", "project": "git:a",
        "at": "2026-12-01T03:00:00Z", "cost_usd": 0.5, "places": [place("vps", true), place("note", true), place("pc", false)]}));
    write("20261202-030000-0002", "b.json", json!({"run_id": "20261202-030000-0002", "project": "git:b",
        "at": "2026-12-02T03:00:00Z", "cost_usd": 0.25}));
    // Do acervo privado: com a memória antiga em uso, fica de fora.
    write("20261202-030000-0002", "c.json", json!({"run_id": "20261202-030000-0002", "project": format!("memory:{}", "a".repeat(64)),
        "at": "2026-12-02T04:00:00Z", "cost_usd": 1.0, "places": []}));
    // Ilegível: conta como projeto, e as notas dos outros seguem somadas.
    write("20261202-030000-0002", "quebrado.json", json!("{"));

    let (status, body) = call(&st, "GET", "/api/dream/runs", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"runs": [
            {"run_id": "20261202-030000-0002", "at": 1_796_180_400, "projects": 2, "cost_usd": 0.25, "notes": {"new": 0, "changed": 0, "removed": 0}},
            {"run_id": "20261201-030000-0001", "at": 1_796_094_000, "projects": 1, "cost_usd": 0.5, "notes": {"new": 1, "changed": 1, "removed": 1}},
        ],
        "month": {"month": "", "key_usd": 0.0, "account_usd": 0.0}, "month_cap_usd": null})
    );

    let (_, recent) = call(&st, "GET", "/api/dream/runs?since=1796150000", Value::Null).await;
    assert_eq!(recent["runs"].as_array().unwrap().len(), 1, "{recent}");
    assert_eq!(recent["runs"][0]["run_id"], "20261202-030000-0002");
    let (status, _) = call(&st, "GET", "/api/dream/runs?since=ontem", Value::Null).await;
    assert_eq!(status, 422);
}

#[tokio::test]
async fn an_unreadable_record_fails_alone_in_the_detail_and_in_the_undo() {
    use super::round::{project_stem, PlaceChange, RunRecord};
    let _t = TESTS.lock().await;
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let (run_id, good, bad) = ("20261202-030000-0002", "git:a/b", "git:a/c");
    let folder = home.path().join("memoria");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.md"), "depois").unwrap();
    let files = |text: &str| std::collections::BTreeMap::from([("a.md".to_owned(), text.to_owned())]);
    let me = super::this_machine(&st);
    let record = RunRecord {
        run_id: run_id.into(),
        project: good.into(),
        at: chrono::DateTime::UNIX_EPOCH,
        cost_usd: 0.0,
        places: vec![PlaceChange {
            machine: me.clone(),
            root: "/srv/b".into(),
            dir: Some(folder.to_string_lossy().into_owned()),
            before: files("antes"),
            after: files("depois"),
            written: true,
            error: None,
            retired: Default::default(),
        }],
        cursors_before: Default::default(),
        last_dream_before: None,
        deferred_before: Default::default(),
        swept: Vec::new(),
        dropped_before: Default::default(),
        dropped: Vec::new(),
        criteria_version: 0,
    };
    let paths = super::Paths::of(&st);
    super::round::save_record(&paths, &record).unwrap();
    let broken = paths.runs().join(run_id).join(format!("{}.json", project_stem(bad)));
    std::fs::write(&broken, "{").unwrap();
    let mut saved = hangar_dream::state::State::default();
    saved.projects.insert(bad.into(), Default::default());
    saved.save(&paths.state()).unwrap();

    let (status, body) = call(&st, "GET", &format!("/api/dream/runs/{run_id}"), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["projects"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["projects"][0]["places"][0]["after"]["a.md"], "depois");
    let empty = &body["projects"][1];
    assert_eq!(empty["project"], bad);
    assert_eq!(empty["places"], json!([{"machine": me, "root": bad, "dir": null, "before": {}, "after": {}, "retired": [], "written": false,
        "error": "dream_record_unreadable"}]));

    // Só o projeto bom: o registro ruim ao lado nem é aberto.
    let undo = format!("/api/dream/runs/{run_id}/undo");
    let q = |id: &str| form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>();
    let (status, body) = call(&st, "POST", &format!("{undo}?project={}", q(good)), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((body["results"].as_array().unwrap().len(), &body["results"][0]["ok"]), (1, &json!(true)), "{body}");
    assert_eq!(std::fs::read_to_string(folder.join("a.md")).unwrap(), "antes");
    let (status, body) = call(&st, "POST", &format!("{undo}?project={}", q(bad)), Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!((&body["results"][0]["ok"], &body["results"][0]["error"]), (&json!(false), &json!("dream_record_unreadable")));

    // A noite inteira: o bom volta e o ruim sai como falha, com o arquivo intacto.
    std::fs::write(folder.join("a.md"), "depois").unwrap();
    let (status, body) = call(&st, "POST", &undo, Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let ok = |project: &str| body["results"].as_array().unwrap().iter().find(|r| r["project"] == project).map(|r| r["ok"].clone());
    assert_eq!((ok(good), ok(bad)), (Some(json!(true)), Some(json!(false))), "{body}");
    assert_eq!(std::fs::read_to_string(folder.join("a.md")).unwrap(), "antes");
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{");
}
