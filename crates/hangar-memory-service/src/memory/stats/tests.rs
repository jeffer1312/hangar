use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use hangar_dream::state::Month;
use hangar_memory::layer::Layer;
use hangar_memory::usage::{self, Action, Count, Day, Event, Outcome};
use hangar_memory::{access, project, settings};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{Census, Week, summarize, timeline};
use crate::dream::peers::MonthSpend;
use crate::dream::round::{RunNotes, RunSummary};

/// Hora local: o dia da série é o do fuso da máquina.
fn local(day: u32, hour: u32) -> DateTime<Utc> {
    Local.with_ymd_and_hms(2026, 12, day, hour, 0, 0).earliest().unwrap().with_timezone(&Utc)
}

fn count(action: Action, hit: u32, empty: u32) -> Count {
    Count { project: "p".into(), provider: "claude".into(), action, layer: Layer::Project, hit, empty }
}

fn run(run_id: &str, at: DateTime<Utc>, notes: RunNotes) -> RunSummary {
    RunSummary { run_id: run_id.into(), at: at.timestamp(), projects: 1, cost_usd: 0.1, notes }
}

#[test]
fn the_week_counts_new_notes_searches_and_dreams_on_each_local_day() {
    let dates: Vec<NaiveDate> = (10..=16).map(|d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap()).collect();
    let mut days: Vec<Day> = dates.iter().map(|d| Day { date: d.format("%Y-%m-%d").to_string(), counts: Vec::new() }).collect();
    days[2].counts = vec![count(Action::Search, 2, 1), count(Action::Recall, 1, 1), count(Action::Read, 4, 0), count(Action::Brief, 5, 0)];
    days[6].counts = vec![count(Action::Search, 0, 2), count(Action::Save, 3, 0)];
    let week = Week {
        dates,
        census: vec![
            Census { count: 3, first_saves: vec![local(9, 12), local(12, 8), local(16, 9)], ..Census::default() },
            Census { count: 2, first_saves: vec![local(16, 10)], ..Census::default() },
        ],
        days,
        unreadable: 0,
    };
    let runs = [
        run("b", local(15, 3), RunNotes { new: 1, changed: 2, removed: 0 }),
        run("a", local(8, 3), RunNotes { new: 5, changed: 0, removed: 0 }),
        RunSummary { cost_usd: 0.5, ..run("c", local(16, 4), RunNotes { new: 0, changed: 0, removed: 0 }) },
    ];
    let month = MonthSpend { key_usd: 1.5, account_usd: 0.25, cap_usd: Some(10.0), cap_known: true };

    let body = summarize(&week, Some(&runs), Some(&month));

    assert_eq!(body["notes"], json!({"total": 5, "new_week": 3, "daily": [0, 0, 1, 0, 0, 0, 2]}));
    assert_eq!(body["uses"], json!({"search": 7, "read": 4, "empty": 4, "daily": [0, 0, 5, 0, 0, 0, 2]}));
    assert_eq!(body["dreams"], json!({"runs": 2, "notes_changed": 3, "daily": [0, 0, 0, 0, 0, 3, 0]}));
    // O gasto por dia só conta as rodadas da janela; a de antes dela fica de fora.
    let spent = json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.5]);
    assert_eq!(body["month"], json!({"key_usd": 1.5, "account_usd": 0.25, "cap_known": true, "cap_usd": 10.0, "daily": spent}));
    // Máquina que sonha de versão anterior: teto desconhecido não aparece como "sem teto".
    let unknown = MonthSpend { cap_usd: None, cap_known: false, ..month };
    assert_eq!(summarize(&week, Some(&runs), Some(&unknown))["month"], json!({"key_usd": 1.5, "account_usd": 0.25, "cap_known": false, "daily": spent}));

    let offline = summarize(&week, None, None);
    assert_eq!((&offline["dreams"], &offline["month"]), (&Value::Null, &Value::Null));
}

#[test]
fn the_spend_of_a_past_month_is_zero() {
    let now = local(16, 12);
    let current = Month { month: now.format("%Y-%m").to_string(), key_usd: 2.0, account_usd: 1.0 };
    assert_eq!(MonthSpend::of(&current, None, now), MonthSpend { key_usd: 2.0, account_usd: 1.0, cap_usd: None, cap_known: true });
    let past = Month { month: "2026-11".into(), ..current };
    assert_eq!(MonthSpend::of(&past, Some(5.0), now), MonthSpend { key_usd: 0.0, account_usd: 0.0, cap_usd: Some(5.0), cap_known: true });
}

async fn get(app: &Router, uri: &str, agent: bool) -> (StatusCode, Value) {
    let mut request = Request::get(uri);
    if agent {
        request = request.header("x-hangar-key", "0123456789abcdef0123456789abcdef").header("x-hangar-session", "tema");
    }
    let response = app.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn event(at: i64, project: &str, provider: &str, action: Action, hits: u32, label: Option<&str>) -> Event {
    Event {
        at,
        project: project.into(),
        provider: provider.into(),
        action,
        result: if hits == 0 { Outcome::Empty } else { Outcome::Hit },
        layer: Layer::Project,
        note_ids: Vec::new(),
        hits,
        label: label.map(str::to_owned),
    }
}

fn dream_record(hangar_dir: &std::path::Path, run_id: &str, at: i64, record: Value) {
    let dir = hangar_dir.join("dream").join("runs").join(run_id);
    fs::create_dir_all(&dir).unwrap();
    let mut record = record;
    record["run_id"] = json!(run_id);
    record["project"] = json!(format!("memory:{}", "a".repeat(64)));
    record["at"] = json!(DateTime::from_timestamp(at, 0).unwrap().to_rfc3339());
    record["cost_usd"] = json!(0.2);
    fs::write(dir.join("projeto.json"), record.to_string()).unwrap();
}

#[tokio::test]
async fn activity_mixes_agent_owner_and_dream_newest_first() {
    // Bem no futuro: a atividade só lê as rodadas dos últimos 14 dias.
    const T: i64 = 4_102_444_800;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = super::super::tests::state(home);
    let hangar_dir = st.hangar_dir.clone();
    let root = hangar_dir.join("memory");
    let generation = settings::read(&hangar_dir).unwrap().generation;
    let alpha = home.join("alpha");
    fs::create_dir_all(&alpha).unwrap();
    let draft = hangar_memory::store::Draft { title: "Fila".into(), body: "Corpo.".into(), ..Default::default() };
    access::in_project(&hangar_dir, generation, &alpha, |store| store.save(draft)).unwrap();
    let id = project::resolve(&root, &alpha).unwrap();

    usage::record(&root, &event(T + 10, &id, "claude", Action::Search, 2, Some("fila"))).unwrap();
    usage::record(&root, &event(T + 30, &id, usage::OWNER, Action::Save, 1, Some("Regra"))).unwrap();
    usage::record(&root, &event(T + 35, &id, usage::OWNER, Action::Read, 1, Some("Lida pelo dono"))).unwrap();
    usage::record(&root, &event(T + 50, &id, "codex", Action::Read, 1, Some("Fila"))).unwrap();
    // Rodada sem `places`: registro de antes do campo não derruba a lista.
    dream_record(&hangar_dir, "20270115-080000-0001", T + 20, json!({}));
    let place = json!({"machine": "local", "root": "r", "dir": null, "before": {"a": "1"}, "after": {"a": "2", "b": "1"}, "written": true, "error": null});
    dream_record(&hangar_dir, "20270115-080040-0002", T + 40, json!({"places": [place]}));

    let app = super::super::router(Arc::new(st));
    let (status, body) = get(&app, "/api/memory/activity?limit=10", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({"items": [
            {"at": T + 50, "kind": "agent_read", "provider": "codex", "project_label": "alpha", "title": "Fila"},
            {"at": T + 40, "kind": "dream", "run_id": "20270115-080040-0002", "projects": 1, "cost_usd": 0.2,
                "notes": {"new": 1, "changed": 1, "removed": 0}},
            {"at": T + 30, "kind": "owner_taught", "project_label": "alpha", "title": "Regra"},
            {"at": T + 20, "kind": "dream", "run_id": "20270115-080000-0001", "projects": 1, "cost_usd": 0.2,
                "notes": {"new": 0, "changed": 0, "removed": 0}},
            {"at": T + 10, "kind": "agent_search", "provider": "claude", "project_label": "alpha", "title": "fila", "hits": 2},
        ]})
    );

    let (_, short) = get(&app, "/api/memory/activity?limit=2", false).await;
    assert_eq!(short["items"].as_array().unwrap().len(), 2);
    assert_eq!(get(&app, "/api/memory/activity", true).await.1["code"], "memory_private");
}

#[tokio::test]
async fn stats_with_the_dreamer_offline_answer_null_for_dreams_and_month() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = super::super::tests::state(home);
    let hangar_dir = st.hangar_dir.clone();
    let generation = settings::read(&hangar_dir).unwrap().generation;
    let alpha = home.join("alpha");
    fs::create_dir_all(&alpha).unwrap();
    let draft = hangar_memory::store::Draft { title: "Fila".into(), body: "Corpo.".into(), ..Default::default() };
    access::in_project(&hangar_dir, generation, &alpha, |store| store.save(draft)).unwrap();
    // A máquina que sonha não está no `peers.json`: a chamada falha como uma fora do ar.
    hangar_dream::config::Config { machine: "vps".into(), ..Default::default() }
        .save(&hangar_dir.join("dream").join("config.json"))
        .unwrap();

    let app = super::super::router(Arc::new(st));
    let (status, body) = get(&app, "/api/memory/stats?days=7", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((&body["dreams"], &body["month"]), (&Value::Null, &Value::Null), "{body}");
    assert_eq!(body["notes"]["total"], 1);
    assert_eq!(body["notes"]["daily"].as_array().unwrap().len(), 7);
    assert_eq!(body["uses"]["daily"], json!([0, 0, 0, 0, 0, 0, 0]));

    assert_eq!(get(&app, "/api/memory/stats", true).await.1["code"], "memory_private");
    settings::set(&hangar_dir, false).unwrap();
    assert_eq!(get(&app, "/api/memory/stats", false).await, (StatusCode::FORBIDDEN, json!({"code": "memory_disabled", "detail": {"code": "memory_disabled"}})));
}

/// Peer que recebe o pedido, avisa e só responde quando o teste soltar.
async fn held_dreamer() -> (std::net::SocketAddr, tokio::sync::mpsc::UnboundedReceiver<()>, tokio::sync::watch::Sender<bool>) {
    let (arrived, seen) = tokio::sync::mpsc::unbounded_channel();
    let (release, released) = tokio::sync::watch::channel(false);
    let app = Router::new().route(
        "/api/dream/runs",
        axum::routing::get(move || {
            let arrived = arrived.clone();
            let mut released = released.clone();
            async move {
                let _ = arrived.send(());
                let _ = released.wait_for(|go| *go).await;
                let body = json!({"runs": [], "month": {"month": "2026-12", "key_usd": 0.0, "account_usd": 0.0}, "month_cap_usd": null});
                hangar_core::http::json_response(StatusCode::OK, body)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, seen, release)
}

#[tokio::test]
async fn stats_stop_waiting_for_a_slow_dreamer_and_answer_null() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = super::super::tests::state(home);
    let (addr, mut seen, release) = held_dreamer().await;
    fs::write(home.join("peers.json"), json!({"vps": {"base_url": format!("http://{addr}/"), "token": "tok"}}).to_string()).unwrap();
    hangar_dream::config::Config { machine: "vps".into(), ..Default::default() }
        .save(&st.hangar_dir.join("dream").join("config.json"))
        .unwrap();

    // O prazo só vence depois de o pedido chegar lá, e a resposta de lá segue presa até o fim.
    let (expire, expired) = tokio::sync::oneshot::channel::<()>();
    let request = Request::get("/api/memory/stats?days=7").body(Body::empty()).unwrap();
    let route = tokio::spawn(super::stats_within(Arc::new(st), request, async move {
        let _ = expired.await;
    }));
    seen.recv().await.expect("a máquina que sonha recebeu o pedido");
    expire.send(()).unwrap();
    let response = route.await.unwrap();
    let status = response.status();
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap();
    release.send_replace(true);

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((&body["dreams"], &body["month"]), (&Value::Null, &Value::Null), "{body}");
    assert_eq!(body["notes"]["daily"].as_array().unwrap().len(), 7);
}

#[test]
fn the_owner_import_line_says_how_many_notes_came_in() {
    let imported = usage::Recent {
        at: 10,
        project: "p1".into(),
        provider: usage::OWNER.into(),
        action: Action::Import,
        result: Outcome::Hit,
        layer: Layer::Project,
        hits: 7,
        label: None,
        note_ids: Vec::new(),
    };
    let labels = HashMap::from([("p1".to_owned(), "alpha".to_owned())]);
    assert_eq!(
        timeline(&[imported], &labels, &[], 10),
        vec![json!({"at": 10, "kind": "owner_imported", "project_label": "alpha", "hits": 7})]
    );
}

#[tokio::test]
async fn stats_leave_out_a_project_that_could_not_be_counted() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let st = super::super::tests::state(home);
    let hangar_dir = st.hangar_dir.clone();
    let generation = settings::read(&hangar_dir).unwrap().generation;
    let (alpha, beta) = (home.join("alpha"), home.join("beta"));
    for (cwd, title) in [(&alpha, "Fila"), (&beta, "Cache")] {
        fs::create_dir_all(cwd).unwrap();
        let draft = hangar_memory::store::Draft { title: title.into(), body: "Corpo.".into(), ..Default::default() };
        access::in_project(&hangar_dir, generation, cwd, |store| store.save(draft)).unwrap();
    }
    // Uma pasta no lugar da trava que a gravação deixou: ler as notas de beta falha.
    let root = hangar_dir.join("memory");
    let beta_id = project::resolve(&root, &beta).unwrap();
    let lock = project::project_dir(&root, &beta_id, None).unwrap().join(".hangar").join("store.lock");
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    hangar_dream::config::Config { machine: "vps".into(), ..Default::default() }
        .save(&hangar_dir.join("dream").join("config.json"))
        .unwrap();

    let app = super::super::router(Arc::new(st));
    let (status, body) = get(&app, "/api/memory/stats?days=7", false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["notes"]["total"], 1, "{body}");
}
