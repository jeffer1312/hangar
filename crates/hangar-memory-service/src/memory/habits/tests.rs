use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_memory::habits::digest::What;
use hangar_memory::habits::files::{self, Choice, Cursor, Engine, GLOBAL};
use hangar_memory::habits::{Book, Habit};

use super::{Action, Reading, Seen, capped, change, thread};

fn event(kind: ChatKind, id: &str, text: &str, offset: u64) -> ChatEvent {
    ChatEvent { kind, id: id.into(), text: Some(text.into()), offset: Some(offset), ..Default::default() }
}

fn texts(reading: &Reading) -> Vec<&str> { reading.digest.lines.iter().map(|l| l.text.as_str()).collect() }

#[test]
fn a_second_reading_brings_only_what_is_new() {
    let mut first = Reading::new(&Cursor::default(), 100., "/t.jsonl".into(), "k", Default::default(), Vec::new());
    first.see(50., &event(ChatKind::UserMsg, "antes", "antes de ligar", 10));
    first.see(100., &event(ChatKind::UserMsg, "a", "primeira", 20));
    first.see(100., &event(ChatKind::UserMsg, "b", "mesma hora", 30));
    assert_eq!(texts(&first), ["primeira", "mesma hora"]);
    let mut second = Reading::new(&first.cursor, 100., "/t.jsonl".into(), "k", Default::default(), Vec::new());
    second.see(100., &event(ChatKind::UserMsg, "a", "primeira", 20));
    second.see(100., &event(ChatKind::UserMsg, "b", "mesma hora", 30));
    second.see(100., &event(ChatKind::UserMsg, "c", "chegou depois", 40));
    second.see(120., &event(ChatKind::UserMsg, "d", "nova", 50));
    assert_eq!(texts(&second), ["chegou depois", "nova"]);
}

#[test]
fn a_busy_conversation_waits_the_interval_and_a_quiet_one_is_read_at_once() {
    let (at, size) = (std::time::Duration::from_secs, |n| ("/t.jsonl".to_owned(), n));
    let mut seen = Seen { read: size(10), last: size(10), read_at: at(1_000), source: None };
    assert!(!seen.due(&size(10), at(1_030)), "nada de novo");
    assert!(!seen.due(&size(20), at(1_060)), "ainda crescendo");
    assert!(!seen.due(&size(30), at(1_090)));
    assert!(seen.due(&size(30), at(1_120)), "parou de crescer");
    assert!(seen.due(&size(40), at(1_300)), "o intervalo passou");
}

#[test]
fn a_message_from_another_session_is_not_the_person() {
    let prompts = std::sync::Arc::new(vec!["Rode com npm.".to_owned()]);
    let mut reading = Reading::new(&Cursor::default(), 0., "/t.jsonl".into(), "k", prompts, Vec::new());
    reading.see(0.5, &event(ChatKind::UserMsg, "t", "Rode com npm.\n\n[Hangar — execução oculta: x]", 0));
    reading.see(0.6, &event(ChatKind::UserMsg, "l", "[loop 1/3] Objetivo: usar npm", 0));
    reading.see(0.7, &event(ChatKind::UserMsg, "f", &hangar_delegation::guidance::with_child_prefix_for("mãe", "use npm", true), 0));
    reading.see(1., &event(ChatKind::UserMsg, "a", "[de: outra] usa npm", 1));
    reading.see(2., &event(ChatKind::UserMsg, "b", "usa pnpm", 2));
    assert_eq!(texts(&reading), ["usa pnpm"]);
    assert_eq!(reading.digest.lines[0].what, What::User);
}

#[test]
fn children_of_one_task_are_the_same_conversation() {
    let row = |name: &str, parent: Option<&str>| serde_json::from_value::<hangar_api::session::SessionRow>(
        serde_json::json!({"name": name, "jsonl": format!("/{name}.jsonl"), "linked_by": parent})).unwrap();
    let rows = [row("mae", None), row("f1", Some("mae")), row("f2", Some("mae")), row("neta", Some("f1")), row("outra", None), row("longe", Some("pc::x"))];
    assert_eq!([0, 1, 2, 3].map(|i| thread(&rows[i], &rows)), ["/mae.jsonl"; 4]);
    assert_eq!([4, 5].map(|i| thread(&rows[i], &rows)), ["/outra.jsonl", "pc::x"]);
    let looped = [row("a", Some("b")), row("b", Some("a"))];
    assert!(!thread(&looped[0], &looped).is_empty());
}

#[test]
fn the_month_cap_stops_only_the_paid_engine() {
    let paid = Choice::default();
    assert!(capped(&paid, 5.) && !capped(&paid, 4.99));
    assert!(!capped(&Choice { month_cap_usd: None, ..paid.clone() }, 500.));
    assert!(!capped(&Choice { engine: Engine::Claude, ..paid }, 500.));
}

#[test]
fn the_owner_moves_a_habit_to_every_project_and_turning_off_drops_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let (root, project) = (dir.path(), "a".repeat(64));
    let habit = Habit { id: "x".into(), trigger: "ao testar".into(), action: "rodar".into(), said: ["a".to_owned()].into(), last_seen: super::now(), ..Default::default() };
    files::set_book(root, &project, &Book { habits: vec![habit] }).unwrap();
    change(root, root, Action::Everywhere { place: project.clone(), id: "x".into() }).unwrap();
    assert!(files::book(root, &project).unwrap().habits.is_empty());
    let everywhere = files::book(root, GLOBAL).unwrap();
    assert_eq!(everywhere.get("x").unwrap().state(super::now()), hangar_memory::habits::State::Active, "passa a valer mesmo em observação");
    let configure = |on| Action::Configure { enabled: Some(on), engine: None, month_cap_usd: None };
    change(root, root, configure(true)).unwrap();
    assert!(files::choice(root).unwrap().since > 0);
    let line = hangar_memory::habits::digest::Line { session: "s".into(), what: What::Tool, text: "x".into() };
    files::append(root, &project, &[line]).unwrap();
    change(root, root, configure(false)).unwrap();
    assert!(files::queues(root).unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_receives_the_habit_when_the_conversation_opens_and_only_the_owner_manages_it() {
    use super::super::tests::{SID, headless, post, state};
    use axum::http::StatusCode;
    use serde_json::json;
    use tower::ServiceExt;

    let tmp = tempfile::tempdir().unwrap();
    headless(tmp.path(), "alpha");
    let st = std::sync::Arc::new(state(tmp.path()));
    let api = super::super::router(st.clone());
    let project = post(&api, json!({"action":"search"}), None, StatusCode::OK).await["scope_id"].as_str().unwrap().to_owned();
    let root = st.hangar_dir.join("memory");
    let habit = |id: &str, rule| Habit { id: id.into(), trigger: "ao testar".into(), action: format!("rodar {id}"), rule,
        last_seen: super::now(), said: ["a".to_owned()].into(), ..Default::default() };
    files::set_book(&root, &project, &Book { habits: vec![habit("forte", true), habit("fraco", false)] }).unwrap();
    let open = || post(&api, json!({"action":"brief"}), Some(SID), StatusCode::OK);
    assert!(!open().await["context"].as_str().unwrap().contains("rodar"), "desligado, nada é entregue");
    files::set_choice(&root, &Choice { enabled: true, ..Default::default() }).unwrap();
    let text = open().await["context"].as_str().unwrap().to_owned();
    assert!(text.contains("ao testar: rodar forte") && !text.contains("rodar fraco"), "{text}");
    assert_eq!(files::book(&root, &project).unwrap().get("forte").unwrap().delivered, 1);

    let ask = |agent: bool| {
        let mut request = axum::http::Request::get(super::PATH);
        if agent { request = request.header("x-hangar-conversation", SID).header("x-hangar-key", "k"); }
        api.clone().oneshot(request.body(axum::body::Body::empty()).unwrap())
    };
    assert_eq!(ask(true).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(ask(false).await.unwrap().status(), StatusCode::OK);
}
